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
//! compositor reports as hidden are not drawn. SIGUSR2 skips to the next shader.
//! `shades-menu` picks a shader or holds one over a socket (see `control.rs`).
//!
//! Surfaces are rendered at the output's logical resolution and upscaled by
//! the compositor, which is plenty for a wallpaper and keeps GPU cost low.

mod blackhole;
mod control;
mod pointer;
mod power;

use std::error::Error;
use std::ffi::c_void;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use glow::HasContext;
use khronos_egl as egl;
use nix::errno::Errno;
use nix::poll::{poll, PollFd, PollFlags, PollTimeout};
use nix::sys::signal::{SigSet, Signal};
use nix::sys::signalfd::{SfdFlags, SignalFd};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_callback::{self, WlCallback}, wl_compositor::WlCompositor, wl_output::{self, WlOutput},
    wl_region::WlRegion, wl_registry::{self, WlRegistry}, wl_surface::WlSurface,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_egl::WlEglSurface;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, ZwlrLayerSurfaceV1},
};

use pointer::{Cursor, Pointer};
use control::{Control, Request};
use power::{BatteryMode, Power};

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
    if [a.fps, a.low_fps].iter().any(|fps| !(0.1..=1000.0).contains(fps)) {
        return Err("frame rates must be between 0.1 and 1000".into());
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

/// Decides when to crossfade between shaders. Driven by shader time, so
/// pausing or throttling never skips ahead.
struct Cycle {
    count: usize,
    /// Infinite when there is nothing to cycle through.
    interval: f64,
    fade: f64,
    /// Random state when shuffling, None to go in order.
    rng: Option<u64>,
    current: usize,
    current_start: f64,
    next: usize,
    /// When the fade into the next shader starts (or started).
    fade_start: f64,
    /// Stay on the current shader instead of moving on by itself.
    held: bool,
}

impl Cycle {
    /// Shuffles if given a (nonzero) random seed.
    fn new(count: usize, cycle: f64, fade: f64, seed: Option<u64>) -> Self {
        // Each shader must be fully visible for at least as long as it fades.
        let interval = if cycle > 0.0 && count > 1 { cycle.max(fade * 2.0) } else { f64::INFINITY };
        let mut c = Cycle {
            count,
            interval,
            fade,
            rng: seed,
            current: 0,
            current_start: 0.0,
            next: 0,
            fade_start: interval,
            held: false,
        };
        if let Some(seed) = seed {
            c.current = (seed >> 11) as usize % count;
        }
        c.next = c.pick();
        c
    }

    /// The shader to show after the current one; never the same one again
    /// unless it is the only one.
    fn pick(&mut self) -> usize {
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
        (self.current + step) % self.count
    }

    /// Makes the next shader current. Its clock started with its fade.
    fn advance(&mut self) {
        self.current = self.next;
        self.current_start = self.fade_start;
        self.fade_start = if self.held { f64::INFINITY } else { self.fade_start + self.interval };
        self.next = self.pick();
    }

    /// Leaves the current shader early: with a crossfade, or at once if
    /// nothing is animating. Skipping again during a fade completes it first.
    fn skip(&mut self, t: f64, animate: bool) {
        if self.count < 2 {
            return;
        }
        if !animate || t >= self.fade_start {
            self.fade_start = self.fade_start.min(t);
            self.advance();
        }
        if animate {
            self.fade_start = t;
        }
    }

    /// The shader being shown, or faded to.
    fn showing(&self, t: f64) -> usize {
        if t >= self.fade_start { self.next } else { self.current }
    }

    /// Holding lets a running fade finish; releasing starts a full interval.
    fn hold(&mut self, held: bool, t: f64) {
        self.held = held;
        if t < self.fade_start {
            self.fade_start = if held { f64::INFINITY } else { t + self.interval };
        }
    }

    /// Switches to a particular shader, with a crossfade if animating.
    fn select(&mut self, index: usize, t: f64, animate: bool) {
        if t >= self.fade_start {
            if index == self.next && animate {
                return;
            }
            self.advance(); // complete the running fade first
        }
        if index == self.current {
            return;
        }
        self.next = index;
        self.fade_start = t;
        if !animate {
            self.advance();
        }
    }

    fn scene(&mut self, t: f64) -> Scene {
        while t >= self.fade_start + self.fade {
            self.advance();
        }
        let fading = t - self.fade_start;
        Scene {
            current: (self.current, (t - self.current_start) as f32),
            incoming: (fading >= 0.0).then(|| {
                let x = fading / self.fade;
                (self.next, fading as f32, (x * x * (3.0 - 2.0 * x)) as f32)
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// EGL / GL
// ---------------------------------------------------------------------------

const VERTEX_SRC: &str = "#version 300 es
void main() {
    // Fullscreen triangle generated from the vertex index; no buffers needed.
    vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
";

const FRAG_PREFIX: &str = "#version 300 es
precision highp float;
uniform vec3 iResolution;
uniform float iTime;
uniform float iFade;  // output alpha; < 1 while crossfading in
uniform vec2 iMouse;  // cursor position, lightly eased
uniform vec2 iLook;   // drifts after it, for parallax; the center if never seen
uniform float iHover; // fades to 0 when the cursor rests or is elsewhere
out vec4 shades_out;
";

/// Colors used without --palette.
const DEFAULT_PALETTE: &str = include_str!("palette.glsl");
/// Noise and color helpers, prepended to every shader.
const COMMON_SRC: &str = include_str!("common.glsl");
const LINE_RESET: &str = "\n#line 1\n";

const FRAG_SUFFIX: &str = "
void main() {
    vec4 c = vec4(0.0, 0.0, 0.0, 1.0);
    mainImage(c, gl_FragCoord.xy);
    shades_out = vec4(c.rgb, iFade);
}
";

const EGL_OPENGL_ES3_BIT: egl::Int = 0x0040;

struct Program {
    program: glow::Program,
    u_resolution: Option<glow::UniformLocation>,
    u_time: Option<glow::UniformLocation>,
    u_fade: Option<glow::UniformLocation>,
    u_mouse: Option<glow::UniformLocation>,
    u_look: Option<glow::UniformLocation>,
    u_hover: Option<glow::UniformLocation>,
    u_wake: Option<glow::UniformLocation>,
    uses_geodesics: bool,
}

unsafe fn upload_geodesics(gl: &glow::Context) -> Result<()> {
    let data = blackhole::table();
    let bytes: Vec<u8> = data.iter().flat_map(|v| v.to_ne_bytes()).collect();
    gl.bind_texture(glow::TEXTURE_2D, Some(gl.create_texture()?));
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        glow::RGBA32F as i32,
        blackhole::WIDTH as i32,
        blackhole::HEIGHT as i32,
        0,
        glow::RGBA,
        glow::FLOAT,
        glow::PixelUnpackData::Slice(Some(&bytes)),
    );
    // Float textures are incomplete with the default (filtering) parameters.
    for parameter in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, parameter, glow::NEAREST as i32);
    }
    Ok(())
}

struct Gfx {
    egl: egl::DynamicInstance<egl::EGL1_4>,
    display: egl::Display,
    config: egl::Config,
    context: egl::Context,
    gl: glow::Context,
    /// One slot per shader, in cycle order; None if it failed to compile.
    programs: Vec<Option<Program>>,
}

impl Gfx {
    /// Sets up EGL and compiles every shader. A shader that fails is reported
    /// and drawn as a plain background; it is an error only if none compile.
    fn new(conn: &Connection, shader_paths: &[PathBuf], palette: &str) -> Result<Self> {
        let egl = unsafe { egl::DynamicInstance::<egl::EGL1_4>::load_required() }
            .map_err(|e| format!("cannot load libEGL: {e}"))?;
        let display_ptr = conn.backend().display_ptr() as *mut c_void;
        let display = unsafe { egl.get_display(display_ptr) }.ok_or("eglGetDisplay failed")?;
        egl.initialize(display)?;
        egl.bind_api(egl::OPENGL_ES_API)?;
        let attributes = [
            egl::SURFACE_TYPE, egl::WINDOW_BIT,
            egl::RENDERABLE_TYPE, EGL_OPENGL_ES3_BIT,
            egl::RED_SIZE, 8, egl::GREEN_SIZE, 8, egl::BLUE_SIZE, 8,
            egl::NONE,
        ];
        let config =
            egl.choose_first_config(display, &attributes)?.ok_or("no suitable EGL config")?;
        let context =
            egl.create_context(display, config, None, &[egl::CONTEXT_CLIENT_VERSION, 3, egl::NONE])?;
        // No surface yet (EGL_KHR_surfaceless_context); enough to compile shaders.
        egl.make_current(display, None, None, Some(context))?;

        let gl = unsafe {
            glow::Context::from_loader_function(|name| {
                egl.get_proc_address(name).map_or(std::ptr::null(), |p| p as *const c_void)
            })
        };
        unsafe {
            // Drawing needs a vertex array bound, even an empty one.
            gl.bind_vertex_array(Some(gl.create_vertex_array()?));
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
            // Gruvbox bg0, shown in place of a shader that failed to compile.
            gl.clear_color(0.157, 0.157, 0.157, 1.0);
        }
        let mut programs: Vec<Option<Program>> = Vec::with_capacity(shader_paths.len());
        for path in shader_paths {
            let src = std::fs::read_to_string(path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            let program = unsafe { build_program(&gl, palette, &src) };
            programs.push(program.map_err(|e| eprintln!("shades: {}: {e}", path.display())).ok());
        }
        if programs.iter().all(Option::is_none) {
            return Err("no shader compiled".into());
        }
        // Solved once, and only if a shader asks. It stays bound to unit 0,
        // which is also every sampler's default.
        if programs.iter().flatten().any(|p| p.uses_geodesics) {
            unsafe { upload_geodesics(&gl)? };
        }
        Ok(Gfx { egl, display, config, context, gl, programs })
    }

    fn make_current(&self, surface: egl::Surface) -> Result<()> {
        Ok(self.egl.make_current(self.display, Some(surface), Some(surface), Some(self.context))?)
    }

    fn create_window(&self, surface: &WlSurface, w: i32, h: i32) -> Result<Window> {
        let native = WlEglSurface::new(surface.id(), w, h)?;
        let handle = native.ptr() as egl::NativeWindowType;
        let surface =
            unsafe { self.egl.create_window_surface(self.display, self.config, handle, None)? };
        // We pace frames ourselves; don't let swap block on the compositor.
        self.make_current(surface)?;
        self.egl.swap_interval(self.display, 0)?;
        Ok(Window { native, surface, size: (w, h) })
    }

    fn draw(&self, window: &Window, scene: &Scene, pointer: &Pointer) -> Result<()> {
        self.make_current(window.surface)?;
        let gl = &self.gl;
        let (w, h) = window.size;
        let input = pointer.uniforms(window.size, Instant::now());
        let pass = |idx: usize, time: f32, fade: f32| unsafe {
            let Some(p) = &self.programs[idx] else {
                // Mid-fade, leave the outgoing shader up until the fade ends.
                if fade == 1.0 {
                    gl.clear(glow::COLOR_BUFFER_BIT);
                }
                return;
            };
            gl.use_program(Some(p.program));
            gl.uniform_3_f32(p.u_resolution.as_ref(), w as f32, h as f32, 1.0);
            gl.uniform_1_f32(p.u_time.as_ref(), time);
            gl.uniform_1_f32(p.u_fade.as_ref(), fade);
            gl.uniform_2_f32(p.u_mouse.as_ref(), input.mouse[0], input.mouse[1]);
            gl.uniform_2_f32(p.u_look.as_ref(), input.look[0], input.look[1]);
            gl.uniform_1_f32(p.u_hover.as_ref(), input.hover);
            gl.uniform_3_f32_slice(p.u_wake.as_ref(), &input.wake);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        };
        unsafe {
            gl.viewport(0, 0, w, h);
            gl.disable(glow::BLEND);
        }
        pass(scene.current.0, scene.current.1, 1.0);
        if let Some((idx, time, alpha)) = scene.incoming {
            // Blend the incoming shader over the current one; no FBOs needed.
            unsafe { gl.enable(glow::BLEND) };
            pass(idx, time, alpha);
        }
        Ok(self.egl.swap_buffers(self.display, window.surface)?)
    }
}

unsafe fn build_program(gl: &glow::Context, palette: &str, shader_src: &str) -> Result<Program> {
    let compile = |kind, sources: &[&str], label: &str| -> Result<glow::Shader> {
        let shader = gl.create_shader(kind)?;
        gl.shader_source(shader, &sources.concat());
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            return Err(format!("{label} failed to compile:\n{}", gl.get_shader_info_log(shader)).into());
        }
        Ok(shader)
    };
    let vs = compile(glow::VERTEX_SHADER, &[VERTEX_SRC], "vertex shader")?;
    let wake = format!("uniform vec3 iWake[{}];\n", pointer::WAKE);
    let lut = blackhole::glsl_constants();
    let fs = compile(
        glow::FRAGMENT_SHADER,
        &[FRAG_PREFIX, &wake, &lut, palette, COMMON_SRC, LINE_RESET, shader_src, FRAG_SUFFIX],
        "fragment shader",
    )?;
    let program = gl.create_program()?;
    gl.attach_shader(program, vs);
    gl.attach_shader(program, fs);
    gl.link_program(program);
    if !gl.get_program_link_status(program) {
        return Err(format!("link failed:\n{}", gl.get_program_info_log(program)).into());
    }
    gl.delete_shader(vs);
    gl.delete_shader(fs);
    Ok(Program {
        program,
        u_resolution: gl.get_uniform_location(program, "iResolution"),
        u_time: gl.get_uniform_location(program, "iTime"),
        u_fade: gl.get_uniform_location(program, "iFade"),
        u_mouse: gl.get_uniform_location(program, "iMouse"),
        u_look: gl.get_uniform_location(program, "iLook"),
        u_hover: gl.get_uniform_location(program, "iHover"),
        u_wake: gl.get_uniform_location(program, "iWake"),
        uses_geodesics: gl.get_uniform_location(program, "iGeodesics").is_some(),
    })
}

// ---------------------------------------------------------------------------
// Wayland
// ---------------------------------------------------------------------------

struct Window {
    native: WlEglSurface,
    surface: egl::Surface,
    size: (i32, i32),
}

struct Output {
    /// wl_registry global name; identifies the output across hotplug events.
    name: u32,
    wl_output: WlOutput,
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    /// Created on the first configure event.
    window: Option<Window>,
    /// The compositor has yet to ask for another frame. It doesn't ask while
    /// the output is off or covered, so nothing is rendered in vain.
    awaiting_frame: bool,
    next_draw: Instant,
    /// Top left corner in the compositor's global coordinates.
    position: (i32, i32),
    pointer: Pointer,
}

impl Output {
    fn ready(&self) -> bool {
        self.window.is_some() && !self.awaiting_frame
    }

    fn draw(&mut self, gfx: &Gfx, scene: &Scene, qh: &QueueHandle<App>) -> Result<()> {
        let Some(window) = &self.window else { return Ok(()) };
        if !self.awaiting_frame {
            self.surface.frame(qh, self.name); // committed by the buffer swap
            self.awaiting_frame = true;
        }
        gfx.draw(window, scene, &self.pointer)
    }

    fn track(&mut self, cursor: Option<(f32, f32)>, now: Instant) {
        let Some(window) = &self.window else { return };
        let (x, y) = self.position;
        let local = cursor.map(|c| (c.0 - x as f32, c.1 - y as f32));
        self.pointer.update(local, window.size, now);
    }
}

struct App {
    compositor: WlCompositor,
    layer_shell: ZwlrLayerShellV1,
    outputs: Vec<Output>,
    gfx: Gfx,
    shader_time: f64,
    last_draw: Instant,
    cycle: Cycle,
    cursor: Cursor,
    /// Shader names (file stems), in cycle order.
    names: Vec<String>,
    /// Where a held shader's name is kept across restarts.
    held_file: Option<PathBuf>,
    /// Set by event handlers, which cannot return errors.
    error: Option<Box<dyn Error>>,
}

impl App {
    fn add_output(&mut self, registry: &WlRegistry, name: u32, version: u32, qh: &QueueHandle<App>) {
        let wl_output: WlOutput = registry.bind(name, version.min(3), qh, name);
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
        // Empty input region so the wallpaper never intercepts pointer events.
        let empty = self.compositor.create_region(qh, ());
        surface.set_input_region(Some(&empty));
        empty.destroy();
        surface.commit();
        self.outputs.push(Output {
            name,
            wl_output,
            surface,
            layer,
            window: None,
            awaiting_frame: false,
            next_draw: Instant::now(),
            position: (0, 0),
            pointer: Pointer::new(Instant::now()),
        });
    }

    fn remove_output(&mut self, name: u32) {
        let Some(i) = self.outputs.iter().position(|o| o.name == name) else { return };
        let out = self.outputs.remove(i);
        if let Some(window) = out.window {
            let _ = self.gfx.egl.destroy_surface(self.gfx.display, window.surface);
        }
        out.layer.destroy();
        out.surface.destroy();
        if out.wl_output.version() >= 3 {
            out.wl_output.release();
        }
    }

    fn configure(&mut self, name: u32, w: i32, h: i32, qh: &QueueHandle<App>) -> Result<()> {
        let Some(out) = self.outputs.iter_mut().find(|o| o.name == name) else { return Ok(()) };
        if let Some(window) = &mut out.window {
            window.native.resize(w, h, 0, 0);
            window.size = (w, h);
        } else {
            out.window = Some(self.gfx.create_window(&out.surface, w, h)?);
        }
        // Always render once (even while paused) so the surface is mapped and
        // shows a frame.
        out.draw(&self.gfx, &self.cycle.scene(self.shader_time), qh)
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
            for out in &mut self.outputs {
                out.draw(&self.gfx, &scene, qh)?;
            }
        }
        Ok(())
    }

    /// Carries out a request from the control socket and returns the reply.
    fn request(
        &mut self,
        request: Option<Request>,
        animate: bool,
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
            Some(Request::Hold(held)) => {
                self.cycle.hold(held.unwrap_or(!self.cycle.held), t);
                self.remember_held();
            }
        }
        let mut reply = format!(
            "held {}\ncycle {}\ncurrent {}\n",
            u8::from(self.cycle.held),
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

    /// Draws every output that is ready for its next frame.
    fn draw_due(&mut self, period: Duration, qh: &QueueHandle<App>) -> Result<()> {
        let now = Instant::now();
        let mut due = self.outputs.iter_mut().filter(|o| o.ready() && o.next_draw <= now).peekable();
        if due.peek().is_none() {
            return Ok(());
        }
        // Time advances only while we are rendering: a pause or a long stall
        // must not make the animation jump.
        let dt = now.duration_since(self.last_draw).min(period.max(Duration::from_millis(100)));
        self.last_draw = now;
        self.shader_time += dt.as_secs_f64();
        let scene = self.cycle.scene(self.shader_time);
        let cursor = self.cursor.position();
        for out in due {
            out.track(cursor, now);
            out.draw(&self.gfx, &scene, qh)?;
            // Keep to a steady beat unless we have fallen behind.
            out.next_draw = (out.next_draw + period).max(now);
        }
        Ok(())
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
                        app.error = Some(e);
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
        if let wl_output::Event::Geometry { x, y, .. } = event {
            if let Some(out) = app.outputs.iter_mut().find(|o| o.name == *name) {
                out.position = (x, y);
            }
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
ignore_events!(WlCompositor, WlRegion, WlSurface, ZwlrLayerShellV1);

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
    let compositor: WlCompositor = globals.bind(&qh, 4..=6, ())?;
    let layer_shell: ZwlrLayerShellV1 =
        globals.bind(&qh, 1..=4, ()).map_err(|_| "compositor lacks wlr-layer-shell")?;
    let seed = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64 | 1);
    let mut app = App {
        compositor,
        layer_shell,
        outputs: Vec::new(),
        gfx,
        shader_time: 0.0,
        last_draw: Instant::now(),
        cycle: Cycle::new(args.shaders.len(), args.cycle, args.fade, args.shuffle.then_some(seed)),
        cursor: Cursor::open(),
        names: args
            .shaders
            .iter()
            .map(|p| p.file_stem().unwrap_or_default().to_string_lossy().into_owned())
            .collect(),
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
    let animating = |power: &Power| !power.paused() && !power::screen_locked();
    let mut animate = animating(&power);
    let mut next_check = Instant::now() + RECHECK;

    loop {
        queue.dispatch_pending(&mut app)?;
        if let Some(e) = app.error.take() {
            return Err(e);
        }
        if animate {
            let fps = if power.throttled() { args.low_fps } else { args.fps };
            app.draw_due(Duration::from_secs_f64(1.0 / fps), &qh)?;
        }
        queue.flush()?;
        let Some(guard) = queue.prepare_read() else { continue };

        // Wake for the next frame or the next periodic check.
        let next_draw = app.outputs.iter().filter(|o| animate && o.ready()).map(|o| o.next_draw).min();
        let wake = next_draw.map_or(next_check, |t| t.min(next_check));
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
            animate = animating(&power);
        }
        if signalled {
            while let Some(info) = signals.read_signal()? {
                match Signal::try_from(info.ssi_signo as i32)? {
                    Signal::SIGUSR1 => {
                        power.toggle();
                        animate = animating(&power);
                    }
                    Signal::SIGUSR2 => app.skip(animate, &qh)?,
                    _ => return Ok(()),
                }
            }
        }
        while let Some(client) = control.accept() {
            let mut result = Ok(());
            control::serve(client, |request| {
                app.request(request, animate, &qh).unwrap_or_else(|e| {
                    let reply = format!("error {e}\n");
                    result = Err(e);
                    reply
                })
            });
            result?;
        }
    }
}

fn main() {
    let args = parse_args().unwrap_or_else(|e| {
        eprintln!("shades: {e}\n{USAGE}");
        std::process::exit(2);
    });
    if let Err(e) = run(&args) {
        eprintln!("shades: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(c.scene(15.1).incoming.is_some());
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
    fn disabled_cycle_stays_put() {
        let mut c = Cycle::new(3, 0.0, 2.0, None);
        let s = c.scene(500.0);
        assert_eq!(s.current.0, 0);
        assert!(s.incoming.is_none());
    }
}
