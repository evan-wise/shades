//! OpenGL ES 3: compiles the shaders and draws them.
//!
//! A shader is a fragment program, `mainImage`, and what its directives ask
//! for (see `directives.rs`): a simulation (`mainState`, kept per output while
//! the shader is on screen) and points (`mainPoint`), added after the image.
//! Shaders compile on first use; one that fails is drawn as a plain
//! background. A shader with a render scale draws into a smaller target,
//! which is stretched over the window when the window is a different size.

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glow::HasContext;
use khronos_egl as egl;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy};
use wayland_egl::WlEglSurface;

use crate::blackhole;
use crate::directives::{self, Directives, StateSize};
use crate::input;
use crate::sky;
use crate::pointer::{self, Pointer, WAKE};
use crate::{Result, Scene};

/// Repeats of the same error message are printed at most this often.
const ERROR_EVERY: Duration = Duration::from_secs(10);

/// Whether an error leaves the EGL context or display unusable, so that
/// drawing cannot resume without a restart. Anything else only loses frames.
pub fn is_fatal(e: &(dyn std::error::Error + 'static)) -> bool {
    matches!(
        e.downcast_ref::<egl::Error>(),
        Some(egl::Error::ContextLost | egl::Error::BadDisplay | egl::Error::NotInitialized)
    )
}

/// Colors used without --palette.
pub const DEFAULT_PALETTE: &str = include_str!("palette.glsl");
/// Noise and color helpers, prepended to every shader.
const COMMON_SRC: &str = include_str!("common.glsl");
const LINE_RESET: &str = "\n#line 1\n";
const EGL_OPENGL_ES3_BIT: egl::Int = 0x0040;

const VERTEX_SRC: &str = "#version 300 es
void main() {
    // Fullscreen triangle generated from the vertex index; no buffers needed.
    vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
";

/// Copies a stretched target to the window: the one pass that is not a shader.
const UPSCALE_SRC: &str = "#version 300 es
precision highp float;
uniform sampler2D uSource;
uniform vec2 uSize;  // the window's size in pixels
out vec4 shades_out;
void main() {
    shades_out = texture(uSource, gl_FragCoord.xy / uSize);
}
";

/// Declares what every shader may use. The host sets all of it per pass.
fn header() -> String {
    let lut = blackhole::glsl_constants();
    let clicks = input::CLICKS;
    format!(
        "#version 300 es
precision highp float;
precision highp int;
precision highp sampler2D;
uniform vec3 iResolution;  // size of the pass: the render size, or the state's
uniform vec3 iOutRes;      // logical output size, in every pass
uniform float iTime;
uniform float iFade;       // output alpha; < 1 while crossfading in
uniform vec2 iMouse;       // cursor position, lightly eased
uniform vec2 iLook;        // drifts after it, for parallax; the center if never seen
uniform float iHover;      // fades to 0 when the cursor rests or is elsewhere
uniform vec3 iWake[{WAKE}];
uniform vec4 iClick[{clicks}];  // x, y, age, kind (0 tap, 1 long press or right)
uniform vec4 iDrag;        // held x, y; movement dx, dy since the last frame
uniform float iPress;      // 1 while held
uniform vec3 iGesture;     // swipe velocity x, y; pinch log-scale
uniform vec2 iPan;         // drag offset with inertia, springs back to 0
uniform vec2 iSun;         // side (-1 left to 1 right), sine of elevation
uniform vec3 iMoon;        // the same, and the phase (0 new, 0.5 full)
uniform sampler2D iState;  // previous simulation state
uniform int iStep;         // 0 on a state's first pass
uniform float iBlend;      // where this frame is between the last two ticks, 0..1
uniform int iPN;           // point count
uniform sampler2D iNoise;  // hash21 at the corners of each lattice cell
out vec4 shades_out;
{lut}",
    )
}

/// Fills the noise table: each texel holds hash21 at a lattice point and at its
/// neighbours to the right, above and diagonally, so that noise() takes one
/// fetch instead of four hashes.
const NOISE_MAIN: &str = "
void main() {
    vec2 p = floor(gl_FragCoord.xy);
    shades_out = vec4(hash21(p), hash21(p + vec2(1, 0)), hash21(p + vec2(0, 1)), hash21(p + 1.0));
}
";
/// The hashes repeat after this many cells, and so does the table.
const NOISE_SIDE: i32 = 1024;

const IMAGE_MAIN: &str = "
void main() {
    vec4 c = vec4(0.0, 0.0, 0.0, 1.0);
    mainImage(c, gl_FragCoord.xy);
    shades_out = vec4(c.rgb, iFade);
}
";

const STATE_MAIN: &str = "
void main() {
    vec4 s = vec4(0.0);
    mainState(s, gl_FragCoord.xy);
    shades_out = s;
}
";

const POINT_VS_MAIN: &str = "
out vec4 vCol;
void main() {
    vec2 p = vec2(0.0);
    vec4 col = vec4(0.0);
    float size = 1.0;
    mainPoint(gl_VertexID % iPN, gl_VertexID / iPN, p, col, size);
    gl_Position = vec4(p / iOutRes.xy * 2.0 - 1.0, 0.0, 1.0);
    gl_PointSize = size * iResolution.y / iOutRes.y;
    vCol = col;
}
";

const POINT_FS_MAIN: &str = "
in vec4 vCol;
void main() {
    float d = clamp(1.0 - 2.0 * length(gl_PointCoord - 0.5), 0.0, 1.0);
    d *= d;
    shades_out = vec4(vCol.rgb, vCol.a * d * iFade);
}
";

/// Largest shader file `Gfx::load` takes. The shipped ones are under 20 kB.
const SOURCE_MAX: u64 = 1 << 18;

/// Reads a shader without ever waiting or running out of memory: a pipe would
/// block the wallpaper, and a device may have no end.
fn read_source(path: &Path) -> std::io::Result<String> {
    use std::io::{Error, ErrorKind, Read};
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new().read(true).custom_flags(nix::fcntl::OFlag::O_NONBLOCK.bits()).open(path)?;
    if !file.metadata()?.is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, "not a regular file"));
    }
    let mut src = String::new();
    if file.take(SOURCE_MAX + 1).read_to_string(&mut src)? as u64 > SOURCE_MAX {
        return Err(Error::new(ErrorKind::InvalidInput, "too large"));
    }
    Ok(src)
}

/// Where a program keeps its uniforms.
#[derive(Clone, Copy)]
struct Locations {
    resolution: Option<glow::UniformLocation>,
    out_res: Option<glow::UniformLocation>,
    time: Option<glow::UniformLocation>,
    fade: Option<glow::UniformLocation>,
    mouse: Option<glow::UniformLocation>,
    look: Option<glow::UniformLocation>,
    hover: Option<glow::UniformLocation>,
    wake: Option<glow::UniformLocation>,
    clicks: Option<glow::UniformLocation>,
    drag: Option<glow::UniformLocation>,
    press: Option<glow::UniformLocation>,
    gesture: Option<glow::UniformLocation>,
    pan: Option<glow::UniformLocation>,
    sun: Option<glow::UniformLocation>,
    moon: Option<glow::UniformLocation>,
    step: Option<glow::UniformLocation>,
    blend: Option<glow::UniformLocation>,
    pn: Option<glow::UniformLocation>,
}

impl Locations {
    unsafe fn of(gl: &glow::Context, p: glow::Program) -> Self {
        let at = |name| gl.get_uniform_location(p, name);
        Locations {
            resolution: at("iResolution"),
            out_res: at("iOutRes"),
            time: at("iTime"),
            fade: at("iFade"),
            mouse: at("iMouse"),
            look: at("iLook"),
            hover: at("iHover"),
            wake: at("iWake"),
            clicks: at("iClick"),
            drag: at("iDrag"),
            press: at("iPress"),
            gesture: at("iGesture"),
            pan: at("iPan"),
            sun: at("iSun"),
            moon: at("iMoon"),
            step: at("iStep"),
            blend: at("iBlend"),
            pn: at("iPN"),
        }
    }
}

#[derive(Clone, Copy)]
struct Pass {
    program: glow::Program,
    at: Locations,
}

/// A compiled shader: its image, and the passes its directives ask for.
#[derive(Clone, Copy)]
pub struct Program {
    image: Pass,
    state: Option<Pass>,
    points: Option<Pass>,
    pub dir: Directives,
    /// Reads the light-path table.
    geodesics: bool,
    /// Uses noise().
    noise: bool,
    /// Responds to the cursor.
    pub pointer: bool,
}

/// A render target: a framebuffer and its texture.
#[derive(Clone, Copy)]
pub struct Target {
    pub fbo: glow::Framebuffer,
    tex: glow::Texture,
    pub size: (i32, i32),
}

/// A simulation's two states; `cur` is the latest.
struct Sim {
    cur: Target,
    next: Target,
    step: i32,
    ticker: Ticker,
}

/// Most ticks made up in one frame; a longer gap is skipped, not replayed.
pub const MAX_TICKS: u32 = 4;

/// Turns frame times into simulation ticks at a fixed rate. It rounds to the
/// nearest tick, so that the jitter of frame times does not make a simulation
/// running at the frame rate step twice and then not at all.
#[derive(Clone, Copy, Default)]
struct Ticker {
    /// The last frame's time; None before the first.
    last: Option<f64>,
    /// Ticks owed, in (-0.5, 0.5) between frames.
    owed: f64,
}

impl Ticker {
    /// The number of ticks to run for a frame at `time`, and how far the frame
    /// is from the tick before the last one (0) to the last one (1).
    fn advance(&mut self, time: f64, rate: f64) -> (u32, f32) {
        let ticks = match self.last.replace(time) {
            // The first frame, or the clock started over.
            // Starting between two ticks keeps a simulation at half the frame
            // rate away from the rounding edge.
            None => {
                self.owed = 0.25;
                1
            }
            Some(last) if time < last => 1,
            Some(last) => {
                self.owed += (time - last) * rate;
                let due = (self.owed + 0.5).floor().max(0.0);
                self.owed -= due;
                if due > f64::from(MAX_TICKS) {
                    self.owed = 0.0;
                    MAX_TICKS
                } else {
                    due as u32
                }
            }
        };
        (ticks, self.blend())
    }

    /// How far the last frame is from the tick before the last one (0) to the
    /// last one (1).
    fn blend(&self) -> f32 {
        (self.owed + 0.5).clamp(0.0, 1.0) as f32
    }
}

enum Slot {
    Pending,
    Ready(Box<Program>),
    Failed,
}

/// One part of a shader, which `--bench` times on its own.
#[derive(Clone, Copy)]
pub enum Part {
    Image,
    Points,
}

/// Where and how a scene is drawn.
#[derive(Clone, Copy)]
pub struct View {
    /// Identifies the output, which keeps its own simulation states.
    pub key: u32,
    /// The output's logical size: what `iOutRes` is.
    pub logical: (i32, i32),
    /// Whether shaders may render below full size (needs wp_viewporter).
    pub scaling: bool,
}

/// What the shaders see of the cursor, touch and gestures, in logical pixels.
pub struct Inputs {
    pub pointer: pointer::Uniforms,
    pub events: input::Uniforms,
    pub sky: sky::Sky,
}

impl Inputs {
    /// Cursor away, nothing pressed.
    pub fn rest(logical: (i32, i32)) -> Self {
        let now = std::time::Instant::now();
        Inputs { pointer: Pointer::new(now).uniforms(logical, now), events: input::Uniforms::default(), sky: sky::now() }
    }
}

/// One pass: its size, the logical size, and how positions map into it.
#[derive(Clone, Copy)]
struct Frame {
    res: (i32, i32),
    logical: (i32, i32),
    time: f32,
    fade: f32,
    step: i32,
    blend: f32,
    /// Pass pixels per logical pixel, for positions.
    scale: [f32; 2],
}

impl Frame {
    fn new(res: (i32, i32), logical: (i32, i32), time: f32, fade: f32) -> Self {
        let scale = [res.0 as f32 / logical.0 as f32, res.1 as f32 / logical.1 as f32];
        Frame { res, logical, time, fade, step: 0, blend: 1.0, scale }
    }
}

/// The window's EGL surface. `size` is the buffer's, which can be smaller than
/// the output when the compositor stretches it.
pub struct Window {
    native: WlEglSurface,
    surface: egl::Surface,
    size: (i32, i32),
}

pub struct Gfx {
    egl: egl::DynamicInstance<egl::EGL1_4>,
    display: egl::Display,
    config: egl::Config,
    context: egl::Context,
    pub gl: glow::Context,
    palette: String,
    names: Vec<String>,
    sources: Vec<String>,
    slots: Vec<Slot>,
    half_float: bool,
    full_float: bool,
    table_loaded: bool,
    noise_loaded: bool,
    upscale: glow::Program,
    upscale_size: Option<glow::UniformLocation>,
    /// One per size in use (outputs of different sizes can need different ones).
    scratch: Vec<Target>,
    /// The last error printed, and when, to keep a persistent one from flooding the log.
    last_error: Option<(String, Instant)>,
    sims: HashMap<(u32, usize), Sim>,
}

/// Whether a float render target of this format is complete.
unsafe fn probe(gl: &glow::Context, internal: u32, ty: u32) -> bool {
    match target(gl, (1, 1), internal, ty, glow::NEAREST, glow::CLAMP_TO_EDGE) {
        Ok(t) => {
            free_target(gl, t);
            true
        }
        Err(_) => false,
    }
}

unsafe fn target(
    gl: &glow::Context,
    size: (i32, i32),
    internal: u32,
    ty: u32,
    filter: u32,
    wrap: u32,
) -> Result<Target> {
    let tex = gl.create_texture()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        internal as i32,
        size.0,
        size.1,
        0,
        glow::RGBA,
        ty,
        glow::PixelUnpackData::Slice(None),
    );
    for parameter in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, parameter, filter as i32);
    }
    for parameter in [glow::TEXTURE_WRAP_S, glow::TEXTURE_WRAP_T] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, parameter, wrap as i32);
    }
    let fbo = gl.create_framebuffer()?;
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(tex), 0);
    let complete = gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;
    gl.bind_framebuffer(glow::FRAMEBUFFER, None);
    let target = Target { fbo, tex, size };
    if !complete {
        free_target(gl, target);
        return Err("render target incomplete".into());
    }
    Ok(target)
}

unsafe fn free_target(gl: &glow::Context, t: Target) {
    gl.delete_framebuffer(t.fbo);
    gl.delete_texture(t.tex);
}

/// Uploads the light-path table as two R32F planes: u on unit 3, aux on unit 2.
unsafe fn upload_table(gl: &glow::Context) -> Result<()> {
    let (u, aux) = blackhole::planes();
    let plane = |unit: u32, data: &[f32], w: usize, h: usize| -> Result<()> {
        // The same bytes as `to_ne_bytes` of each float: f32 has no padding.
        let bytes = std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 4);
        gl.active_texture(unit);
        gl.bind_texture(glow::TEXTURE_2D, Some(gl.create_texture()?));
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::R32F as i32,
            w as i32,
            h as i32,
            0,
            glow::RED,
            glow::FLOAT,
            glow::PixelUnpackData::Slice(Some(bytes)),
        );
        // Float textures are incomplete with the default (filtering) parameters.
        for parameter in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, parameter, glow::NEAREST as i32);
        }
        Ok(())
    };
    plane(glow::TEXTURE3, &u, blackhole::WIDTH, blackhole::HEIGHT)?;
    plane(glow::TEXTURE2, &aux, blackhole::WIDTH.max(blackhole::HEIGHT), 2)?;
    gl.active_texture(glow::TEXTURE0);
    Ok(())
}

unsafe fn compile(gl: &glow::Context, kind: u32, sources: &[&str]) -> Result<glow::Shader> {
    let shader = gl.create_shader(kind)?;
    gl.shader_source(shader, &sources.concat());
    gl.compile_shader(shader);
    if !gl.get_shader_compile_status(shader) {
        let label = if kind == glow::VERTEX_SHADER { "vertex" } else { "fragment" };
        return Err(format!("{label} shader failed to compile:\n{}", gl.get_shader_info_log(shader)).into());
    }
    Ok(shader)
}

unsafe fn link(gl: &glow::Context, vs: &[&str], fs: &[&str]) -> Result<glow::Program> {
    let vs = compile(gl, glow::VERTEX_SHADER, vs)?;
    let fs = compile(gl, glow::FRAGMENT_SHADER, fs)?;
    let program = gl.create_program()?;
    gl.attach_shader(program, vs);
    gl.attach_shader(program, fs);
    gl.link_program(program);
    if !gl.get_program_link_status(program) {
        return Err(format!("link failed:\n{}", gl.get_program_info_log(program)).into());
    }
    gl.delete_shader(vs);
    gl.delete_shader(fs);
    Ok(program)
}

impl Gfx {
    /// For the wallpaper: EGL on the Wayland display.
    pub fn new(conn: &Connection, shader_paths: &[PathBuf], palette: &str) -> Result<Self> {
        let egl = unsafe { egl::DynamicInstance::<egl::EGL1_4>::load_required() }
            .map_err(|e| format!("cannot load libEGL: {e}"))?;
        let display_ptr = conn.backend().display_ptr() as *mut c_void;
        let display = unsafe { egl.get_display(display_ptr) }.ok_or("eglGetDisplay failed")?;
        Self::setup(egl, display, egl::WINDOW_BIT, shader_paths, palette)
    }

    /// `surface_type` is WINDOW_BIT for the wallpaper, PBUFFER_BIT for `--bench`.
    pub fn setup(
        egl: egl::DynamicInstance<egl::EGL1_4>,
        display: egl::Display,
        surface_type: egl::Int,
        shader_paths: &[PathBuf],
        palette: &str,
    ) -> Result<Self> {
        egl.initialize(display)?;
        egl.bind_api(egl::OPENGL_ES_API)?;
        let attributes = [
            egl::SURFACE_TYPE, surface_type,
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
        let (upscale, upscale_size) = unsafe {
            let program = link(&gl, &[VERTEX_SRC], &[UPSCALE_SRC])?;
            gl.use_program(Some(program));
            if let Some(loc) = gl.get_uniform_location(program, "uSource") {
                gl.uniform_1_i32(Some(&loc), 0);
            }
            (program, gl.get_uniform_location(program, "uSize"))
        };
        let half_float = unsafe { probe(&gl, glow::RGBA16F, glow::HALF_FLOAT) };
        let full_float = unsafe { probe(&gl, glow::RGBA32F, glow::FLOAT) };
        // Shaders that need a float target this GPU lacks are left out here, so
        // that the cycle, the menu and --bench never show a blank frame for them.
        let mut names = Vec::new();
        let mut sources = Vec::new();
        for path in shader_paths {
            let src = std::fs::read_to_string(path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            if let Ok(dir) = directives::parse(&src) {
                let lacks = match dir.state {
                    Some(state) if state.full => !full_float,
                    Some(_) => !half_float,
                    None => false,
                };
                if lacks {
                    eprintln!("shades: skipping {}: it needs a float render target, which this GPU lacks", path.display());
                    continue;
                }
            }
            sources.push(src);
            names.push(path.file_stem().unwrap_or_default().to_string_lossy().into_owned());
        }
        if names.is_empty() {
            return Err("no shader can run on this GPU".into());
        }
        let mut gfx = Gfx {
            egl,
            display,
            config,
            context,
            gl,
            palette: palette.to_string(),
            slots: names.iter().map(|_| Slot::Pending).collect(),
            names,
            sources,
            half_float,
            full_float,
            table_loaded: false,
            noise_loaded: false,
            upscale,
            upscale_size,
            scratch: Vec::new(),
            last_error: None,
            sims: HashMap::new(),
        };
        // Compiled in order until one works, so the first shader is ready at once
        // and the others compile when shown. An error only if none compiles.
        for idx in 0..gfx.slots.len() {
            gfx.ensure(idx);
            if gfx.program(idx).is_some() {
                return Ok(gfx);
            }
        }
        Err("no shader compiled".into())
    }

    fn make_current(&self, surface: egl::Surface) -> Result<()> {
        Ok(self.egl.make_current(self.display, Some(surface), Some(surface), Some(self.context))?)
    }

    pub fn create_window(&self, surface: &WlSurface, w: i32, h: i32) -> Result<Window> {
        let native = WlEglSurface::new(surface.id(), w, h)?;
        let handle = native.ptr() as egl::NativeWindowType;
        let surface =
            unsafe { self.egl.create_window_surface(self.display, self.config, handle, None)? };
        // We pace frames ourselves; don't let swap block on the compositor.
        self.make_current(surface)?;
        self.egl.swap_interval(self.display, 0)?;
        Ok(Window { native, surface, size: (w, h) })
    }

    pub fn destroy_window(&self, window: Window) {
        let _ = self.egl.destroy_surface(self.display, window.surface);
    }

    /// Frees what an output's simulations hold, when the output goes away.
    pub fn forget_output(&mut self, key: u32) {
        self.forget(|(output, _)| *output != key);
    }

    /// Compiles shader `idx` if it has not been tried yet.
    /// Shader names (file stems), in cycle order, without the ones left out.
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Prints `e` unless the same message was printed within ERROR_EVERY.
    pub fn report(&mut self, e: &dyn std::error::Error) {
        let msg = e.to_string();
        let now = Instant::now();
        if let Some((last, at)) = &self.last_error {
            if *last == msg && now.duration_since(*at) < ERROR_EVERY {
                return;
            }
        }
        eprintln!("shades: {msg}");
        self.last_error = Some((msg, now));
    }

    pub fn ensure(&mut self, idx: usize) {
        if !matches!(self.slots[idx], Slot::Pending) {
            return;
        }
        match unsafe { self.build(&self.sources[idx]) } {
            Ok(p) => {
                if let Err(e) = self.prepare(&p) {
                    eprintln!("shades: {e}");
                }
                self.slots[idx] = Slot::Ready(Box::new(p));
            }
            Err(e) => {
                eprintln!("shades: {}: {e}", self.names[idx]);
                self.slots[idx] = Slot::Failed;
            }
        }
    }

    /// Makes the tables that `program` reads, unless they are there already.
    fn prepare(&mut self, program: &Program) -> Result<()> {
        if program.geodesics && !self.table_loaded {
            unsafe { upload_table(&self.gl) }.map_err(|e| format!("light-path table: {e}"))?;
            self.table_loaded = true;
        }
        if program.noise && !self.noise_loaded {
            unsafe { self.bake_noise() }.map_err(|e| format!("noise table: {e}"))?;
            self.noise_loaded = true;
        }
        Ok(())
    }

    /// Adds the shader at `path`, or replaces the one of its name, and returns
    /// its index. One that can't be used changes nothing.
    pub fn load(&mut self, path: &Path) -> Result<usize> {
        let name = path.file_stem().ok_or("no file name")?.to_string_lossy().into_owned();
        let src = read_source(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let program = unsafe { self.build(&src) }?;
        self.prepare(&program)?;
        let slot = Slot::Ready(Box::new(program));
        let Some(idx) = self.names.iter().position(|n| *n == name) else {
            self.names.push(name);
            self.sources.push(src);
            self.slots.push(slot);
            return Ok(self.slots.len() - 1);
        };
        // Its simulation belonged to the old source.
        self.forget(|&(_, shader)| shader != idx);
        self.sources[idx] = src;
        if let Slot::Ready(old) = std::mem::replace(&mut self.slots[idx], slot) {
            for pass in [Some(old.image), old.state, old.points].into_iter().flatten() {
                unsafe { self.gl.delete_program(pass.program) };
            }
        }
        Ok(idx)
    }

    /// Compiles one shader that hasn't been tried; false once all have.
    pub fn warm(&mut self) -> bool {
        let pending = self.slots.iter().position(|s| matches!(s, Slot::Pending));
        if let Some(idx) = pending {
            self.ensure(idx);
        }
        pending.is_some()
    }

    /// The compiled shader `idx`, if it compiled.
    pub fn program(&self, idx: usize) -> Option<Program> {
        match self.slots.get(idx)? {
            Slot::Ready(p) => Some(**p),
            _ => None,
        }
    }

    /// The lowest frame-rate cap among the shaders in `scene`.
    pub fn fps_cap(&self, scene: &Scene) -> f64 {
        self.shown(scene).filter_map(|i| self.program(i)?.dir.fps).fold(f64::INFINITY, f64::min)
    }

    /// The frame-rate cap while nothing is happening. A crossfade is something
    /// happening, so only a lone shader can ask for less than usual.
    pub fn idle_cap(&self, scene: &Scene) -> f64 {
        let lone = scene.incoming.is_none().then(|| self.program(scene.current.0)).flatten();
        lone.and_then(|p| p.dir.idle).unwrap_or(f64::INFINITY)
    }

    /// Whether a shader in `scene` responds to the cursor.
    pub fn responds_to_pointer(&self, scene: &Scene) -> bool {
        self.shown(scene).any(|i| self.program(i).is_some_and(|p| p.pointer))
    }

    fn shown<'a>(&self, scene: &'a Scene) -> impl Iterator<Item = usize> + 'a {
        std::iter::once(scene.current.0).chain(scene.incoming.map(|(i, _, _)| i))
    }

    /// The size a shader renders at for an output of `logical` size.
    pub fn render_size(&self, idx: usize, view: View) -> (i32, i32) {
        let scale = match (view.scaling, self.program(idx)) {
            (true, Some(p)) => p.dir.scale,
            _ => 1.0,
        };
        let (w, h) = view.logical;
        ((w as f32 * scale).round().max(1.0) as i32, (h as f32 * scale).round().max(1.0) as i32)
    }

    /// Draws one frame of `scene` into `window`. An error is returned only when
    /// it is fatal (see `is_fatal`). Otherwise the result says whether a frame
    /// was presented. A shader whose drawing fails is marked failed and drawn as
    /// a flat background from then on.
    pub fn draw(&mut self, window: &mut Window, view: View, scene: &Scene, inputs: &Inputs) -> Result<bool> {
        let result = self.draw_frame(window, view, scene, inputs);
        match result {
            Ok(()) => Ok(true),
            Err(e) if is_fatal(e.as_ref()) => Err(e),
            Err(e) => {
                self.report(e.as_ref());
                Ok(false)
            }
        }
    }

    fn draw_frame(&mut self, window: &mut Window, view: View, scene: &Scene, inputs: &Inputs) -> Result<()> {
        self.make_current(window.surface)?;
        self.ensure(scene.current.0);
        // The window is as large as the current shader renders; the compositor
        // stretches it. In a fade it is as large as the sharper of the two, so
        // that the incoming one doesn't sharpen all at once when the fade ends.
        let mut size = self.render_size(scene.current.0, view);
        if let Some((next, ..)) = scene.incoming {
            self.ensure(next);
            let other = self.render_size(next, view);
            size = (size.0.max(other.0), size.1.max(other.1));
        }
        if window.size != size {
            window.native.resize(size.0, size.1, 0, 0);
            window.size = size;
        }
        if let Err(e) = self.compose(view, (None, size), scene, inputs) {
            if is_fatal(e.as_ref()) {
                return Err(e);
            }
            // Drop the shaders on screen and draw this frame again, flat.
            let mut shown = vec![scene.current.0];
            shown.extend(scene.incoming.map(|s| s.0));
            for idx in shown {
                self.slots[idx] = Slot::Failed;
            }
            self.report(e.as_ref());
            self.compose(view, (None, size), scene, inputs)?;
        }
        Ok(self.egl.swap_buffers(self.display, window.surface)?)
    }

    /// Draws `scene` into `dest`, a framebuffer (None: the window) of `dest_size`.
    /// A shader that renders at another size goes through a scratch target, and
    /// the crossfade blends it in afterwards.
    pub fn compose(
        &mut self,
        view: View,
        dest: (Option<glow::Framebuffer>, (i32, i32)),
        scene: &Scene,
        inputs: &Inputs,
    ) -> Result<()> {
        let mut shown = vec![(scene.current.0, scene.current.1, 1.0f32)];
        shown.extend(scene.incoming);
        let indices: Vec<usize> = shown.iter().map(|s| s.0).collect();
        for &idx in &indices {
            self.ensure(idx);
        }
        self.forget(|(output, idx)| *output != view.key || indices.contains(idx));
        for &(idx, time, _) in &shown {
            if self.program(idx).is_some_and(|p| p.dir.state.is_some()) {
                self.run_sim((view.key, idx), view.logical, time, inputs)?;
            }
        }
        let (dest_fbo, dest_size) = dest;
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, dest_fbo);
            self.gl.viewport(0, 0, dest_size.0, dest_size.1);
        }
        for &(idx, time, fade) in &shown {
            let res = self.render_size(idx, view);
            let Some(p) = self.program(idx) else {
                // Mid-fade, leave the outgoing shader up until the fade ends.
                if fade == 1.0 {
                    unsafe { self.gl.clear(glow::COLOR_BUFFER_BIT) };
                }
                continue;
            };
            let mut frame = Frame::new(res, view.logical, time, fade);
            let scratch = if res == dest_size { None } else { Some(self.scratch(res)?) };
            let state = self.sims.get(&(view.key, idx));
            if let Some(sim) = state {
                frame.blend = sim.ticker.blend();
            }
            unsafe {
                match scratch {
                    None => {
                        self.image_pass(&p, state, frame, inputs, fade < 1.0);
                        self.points_pass(&p, frame, inputs);
                    }
                    Some(target) => {
                        self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.fbo));
                        self.gl.viewport(0, 0, res.0, res.1);
                        self.image_pass(&p, state, frame, inputs, false);
                        self.points_pass(&p, frame, inputs);
                        self.upscale(target, (dest_fbo, dest_size), fade < 1.0);
                    }
                }
            }
        }
        Ok(())
    }

    /// Runs the ticks of a simulation that are due at `time`.
    fn run_sim(&mut self, key: (u32, usize), logical: (i32, i32), time: f32, inputs: &Inputs) -> Result<()> {
        let Some(spec) = self.program(key.1).and_then(|p| p.dir.state) else { return Ok(()) };
        // Creates the state, if there is none yet at this size.
        self.step_sim(key, logical, time, inputs, 0)?;
        let Some(sim) = self.sims.get_mut(&key) else { return Ok(()) };
        let (ticks, _) = sim.ticker.advance(f64::from(time), f64::from(spec.rate));
        self.step_sim(key, logical, time, inputs, ticks * spec.steps)
    }

    /// Runs `steps` passes of shader `idx`'s simulation for the output `key`.
    pub fn step_sim(
        &mut self,
        key: (u32, usize),
        logical: (i32, i32),
        time: f32,
        inputs: &Inputs,
        steps: u32,
    ) -> Result<()> {
        let Some(p) = self.program(key.1) else { return Ok(()) };
        let (Some(spec), Some(pass)) = (p.dir.state, p.state) else { return Ok(()) };
        let (size, scale) = match spec.size {
            StateSize::Divide(n) => {
                let size = ((logical.0 as u32 / n).max(1) as i32, (logical.1 as u32 / n).max(1) as i32);
                (size, [size.0 as f32 / logical.0 as f32, size.1 as f32 / logical.1 as f32])
            }
            StateSize::Fixed(w, h) => ((w, h), [1.0, 1.0]),
        };
        // A simulation starts from nothing: iStep 0 is its first pass.
        let mut sim = match self.sims.remove(&key) {
            Some(sim) if sim.cur.size == size => sim,
            old => {
                if let Some(old) = old {
                    unsafe { self.free_sim(old) };
                }
                let (internal, ty, filter) = if spec.full {
                    (glow::RGBA32F, glow::FLOAT, glow::NEAREST)
                } else {
                    (glow::RGBA16F, glow::HALF_FLOAT, glow::LINEAR)
                };
                let make = || unsafe { target(&self.gl, size, internal, ty, filter, glow::REPEAT) };
                Sim { cur: make()?, next: make()?, step: 0, ticker: Ticker::default() }
            }
        };
        for _ in 0..steps {
            unsafe {
                let gl = &self.gl;
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(sim.next.fbo));
                gl.viewport(0, 0, size.0, size.1);
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(sim.cur.tex));
                gl.disable(glow::BLEND);
                let frame = Frame { res: size, logical, time, fade: 1.0, step: sim.step, blend: 1.0, scale };
                self.set_frame(&pass, frame, inputs, 0);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
            std::mem::swap(&mut sim.cur, &mut sim.next);
            sim.step += 1;
        }
        self.sims.insert(key, sim);
        Ok(())
    }

    /// A target of `size` for drawing shaders that render below full size.
    pub fn scratch(&mut self, size: (i32, i32)) -> Result<Target> {
        if let Some(t) = self.scratch.iter().find(|t| t.size == size) {
            return Ok(*t);
        }
        let t = unsafe {
            target(&self.gl, size, glow::RGBA8, glow::UNSIGNED_BYTE, glow::LINEAR, glow::CLAMP_TO_EDGE)?
        };
        self.scratch.push(t);
        Ok(t)
    }

    /// A target of `size` for the caller to draw into and `discard`.
    pub fn canvas(&self, size: (i32, i32)) -> Result<Target> {
        unsafe { target(&self.gl, size, glow::RGBA8, glow::UNSIGNED_BYTE, glow::LINEAR, glow::CLAMP_TO_EDGE) }
    }

    pub fn discard(&self, target: Target) {
        unsafe { free_target(&self.gl, target) };
    }

    /// Draws one part of shader `idx` into the bound target, at its render size,
    /// for `--bench`. The simulation is only read.
    pub fn draw_part(&self, idx: usize, part: Part, view: View, time: f32, inputs: &Inputs) {
        let Some(p) = self.program(idx) else { return };
        let frame = Frame::new(self.render_size(idx, view), view.logical, time, 1.0);
        unsafe {
            match part {
                Part::Image => self.image_pass(&p, self.sims.get(&(view.key, idx)), frame, inputs, false),
                Part::Points => self.points_pass(&p, frame, inputs),
            }
        }
    }

    /// Drops the simulations that `keep` rejects.
    fn forget(&mut self, keep: impl Fn(&(u32, usize)) -> bool) {
        let stale: Vec<(u32, usize)> = self.sims.keys().filter(|k| !keep(k)).copied().collect();
        for key in stale {
            if let Some(sim) = self.sims.remove(&key) {
                unsafe { self.free_sim(sim) };
            }
        }
    }

    unsafe fn free_sim(&self, sim: Sim) {
        free_target(&self.gl, sim.cur);
        free_target(&self.gl, sim.next);
    }

    /// Fills in the uniforms of `pass`. Positions are scaled by the frame's scale.
    unsafe fn set_frame(&self, pass: &Pass, f: Frame, inputs: &Inputs, count: i32) {
        let gl = &self.gl;
        let u = &pass.at;
        let [kx, ky] = f.scale;
        gl.use_program(Some(pass.program));
        gl.uniform_3_f32(u.resolution.as_ref(), f.res.0 as f32, f.res.1 as f32, 1.0);
        gl.uniform_3_f32(u.out_res.as_ref(), f.logical.0 as f32, f.logical.1 as f32, 1.0);
        gl.uniform_1_f32(u.time.as_ref(), f.time);
        gl.uniform_1_f32(u.fade.as_ref(), f.fade);
        gl.uniform_1_i32(u.step.as_ref(), f.step);
        gl.uniform_1_f32(u.blend.as_ref(), f.blend);
        gl.uniform_1_i32(u.pn.as_ref(), count);
        let p = &inputs.pointer;
        gl.uniform_2_f32(u.mouse.as_ref(), p.mouse[0] * kx, p.mouse[1] * ky);
        gl.uniform_2_f32(u.look.as_ref(), p.look[0] * kx, p.look[1] * ky);
        gl.uniform_1_f32(u.hover.as_ref(), p.hover);
        let mut wake = p.wake;
        for w in wake.as_chunks_mut::<3>().0 {
            w[0] *= kx;
            w[1] *= ky;
        }
        gl.uniform_3_f32_slice(u.wake.as_ref(), &wake);
        let e = &inputs.events;
        let mut clicks = e.clicks;
        for c in &mut clicks {
            c[0] *= kx;
            c[1] *= ky;
        }
        gl.uniform_4_f32_slice(u.clicks.as_ref(), clicks.as_flattened());
        let d = e.drag;
        gl.uniform_4_f32(u.drag.as_ref(), d[0] * kx, d[1] * ky, d[2] * kx, d[3] * ky);
        gl.uniform_1_f32(u.press.as_ref(), e.press);
        let g = e.gesture;
        gl.uniform_3_f32(u.gesture.as_ref(), g[0] * kx, g[1] * ky, g[2]);
        gl.uniform_2_f32(u.pan.as_ref(), e.pan[0] * kx, e.pan[1] * ky);
        let [sx, sy] = inputs.sky.sun;
        gl.uniform_2_f32(u.sun.as_ref(), sx, sy);
        let [mx, my, phase] = inputs.sky.moon;
        gl.uniform_3_f32(u.moon.as_ref(), mx, my, phase);
    }

    /// The image, drawn into the bound target. `state` is the shader's simulation, if any.
    unsafe fn image_pass(&self, p: &Program, state: Option<&Sim>, f: Frame, inputs: &Inputs, blend: bool) {
        let gl = &self.gl;
        if let Some(sim) = state {
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(sim.cur.tex));
        }
        if blend {
            gl.enable(glow::BLEND);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
        } else {
            gl.disable(glow::BLEND);
        }
        self.set_frame(&p.image, f, inputs, 0);
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
    }

    /// The points, drawn into the bound target: added to it, or blended over
    /// it by their alpha. The target's alpha is kept. Positions are in logical pixels.
    unsafe fn points_pass(&self, p: &Program, f: Frame, inputs: &Inputs) {
        let (Some(pass), Some(points)) = (p.points, p.dir.points) else { return };
        let gl = &self.gl;
        gl.enable(glow::BLEND);
        if points.alpha {
            gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::ZERO, glow::ONE);
        } else {
            gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE, glow::ZERO, glow::ONE);
        }
        let f = Frame { scale: [1.0, 1.0], ..f };
        self.set_frame(&pass, f, inputs, points.count as i32);
        gl.draw_arrays(glow::POINTS, 0, (points.count * points.per_particle) as i32);
        gl.disable(glow::BLEND);
    }

    /// Stretches a scratch target over `dest`.
    unsafe fn upscale(&self, src: Target, dest: (Option<glow::Framebuffer>, (i32, i32)), blend: bool) {
        let gl = &self.gl;
        let (fbo, (w, h)) = dest;
        gl.bind_framebuffer(glow::FRAMEBUFFER, fbo);
        gl.viewport(0, 0, w, h);
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(src.tex));
        gl.use_program(Some(self.upscale));
        gl.uniform_2_f32(self.upscale_size.as_ref(), w as f32, h as f32);
        if blend {
            gl.enable(glow::BLEND);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
        } else {
            gl.disable(glow::BLEND);
        }
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
    }

    /// Draws the noise table, with the shaders' own hash, and leaves it on unit 4.
    unsafe fn bake_noise(&self) -> Result<()> {
        let gl = &self.gl;
        let head = header();
        let program = link(gl, &[VERTEX_SRC], &[&head, &self.palette, COMMON_SRC, NOISE_MAIN])?;
        let (internal, ty) =
            if self.half_float { (glow::RGBA16F, glow::HALF_FLOAT) } else { (glow::RGBA8, glow::UNSIGNED_BYTE) };
        gl.active_texture(glow::TEXTURE4);
        let table = target(gl, (NOISE_SIDE, NOISE_SIDE), internal, ty, glow::NEAREST, glow::REPEAT)?;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(table.fbo));
        gl.viewport(0, 0, NOISE_SIDE, NOISE_SIDE);
        gl.disable(glow::BLEND);
        gl.use_program(Some(program));
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gl.delete_framebuffer(table.fbo);
        gl.delete_program(program);
        gl.active_texture(glow::TEXTURE0);
        Ok(())
    }

    /// Compiles one shader source with its passes.
    unsafe fn build(&self, src: &str) -> Result<Program> {
        let dir = directives::parse(src)?;
        if let Some(state) = dir.state {
            let have = if state.full { self.full_float } else { self.half_float };
            if !have {
                return Err("needs a float render target, which this GPU lacks".into());
            }
        }
        let head = header();
        let head = head.as_str();
        let palette = self.palette.as_str();
        let image = self.link_pass(
            &[VERTEX_SRC],
            &[head, "", palette, COMMON_SRC, LINE_RESET, src, IMAGE_MAIN],
        )?;
        let state = match dir.state {
            Some(_) => Some(self.link_pass(
                &[VERTEX_SRC],
                &[head, "#define STATE_PASS\n", palette, COMMON_SRC, LINE_RESET, src, STATE_MAIN],
            )?),
            None => None,
        };
        let points = match dir.points {
            Some(_) => Some(self.link_pass(
                &[head, "#define POINT_VS\n#define gl_FragCoord vec4(0.0)\n", palette, COMMON_SRC, LINE_RESET, src, POINT_VS_MAIN],
                &[head, "#define POINT_FS\n", palette, COMMON_SRC, LINE_RESET, src, POINT_FS_MAIN],
            )?),
            None => None,
        };
        let gl = &self.gl;
        let geodesics = gl.get_uniform_location(image.program, "iGeodesics").is_some();
        let noise = [Some(image), state, points]
            .into_iter()
            .flatten()
            .any(|pass| gl.get_uniform_location(pass.program, "iNoise").is_some());
        let at = image.at;
        let pointer = [at.mouse, at.look, at.hover, at.wake].iter().any(Option::is_some);
        Ok(Program { image, state, points, dir, geodesics, noise, pointer })
    }

    unsafe fn link_pass(&self, vs: &[&str], fs: &[&str]) -> Result<Pass> {
        let gl = &self.gl;
        let program = link(gl, vs, fs)?;
        // Samplers keep these units: 1 for the simulation state, 2 and 3 for the light paths, 4 for the noise.
        gl.use_program(Some(program));
        for (name, unit) in [("iState", 1), ("iGeoAux", 2), ("iGeodesics", 3), ("iNoise", 4)] {
            if let Some(loc) = gl.get_uniform_location(program, name) {
                gl.uniform_1_i32(Some(&loc), unit);
            }
        }
        Ok(Pass { program, at: Locations::of(gl, program) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_regular_files_of_a_sane_size() {
        let dir = std::env::temp_dir().join(format!("shades-source-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let (good, big, pipe) = (dir.join("good"), dir.join("big"), dir.join("pipe"));
        std::fs::write(&good, "x").unwrap();
        std::fs::write(&big, vec![b'x'; SOURCE_MAX as usize + 1]).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        let ok = [good.as_path(), &big, &pipe, &dir, Path::new("/dev/zero")].map(|p| read_source(p).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(ok, [true, false, false, false, false]);
    }
    use std::path::Path;

    /// Renders every shader in `SHADES_RENDER` (default: shaders/) offscreen at
    /// 960x600 into `SHADES_RENDER_OUT` (default: the temp directory), as PNGs:
    /// each alone, and a crossfade into the next one (which may have another
    /// scale). The palette is `SHADES_RENDER_PALETTE` if given.
    /// Needs EGL_PLATFORM=surfaceless. Run with `cargo test -- --ignored`.
    #[test]
    fn a_simulation_ticks_evenly_through_jittery_frames() {
        for (rate, pattern) in [(60.0, &[1u32][..]), (30.0, &[1, 0])] {
            let mut ticker = Ticker::default();
            ticker.advance(0.0, rate);
            let ticks: Vec<u32> = (1..240)
                .map(|f| {
                    let jitter = if f % 3 == 0 { 0.0015 } else { -0.0007 };
                    ticker.advance(f64::from(f) / 60.0 + jitter, rate).0
                })
                .collect();
            let total: u32 = ticks.iter().sum();
            assert!((f64::from(total) - 239.0 * rate / 60.0).abs() <= 1.0, "{rate}: {total}");
            if rate == 60.0 {
                assert!(ticks.iter().all(|&t| t == pattern[0]), "{ticks:?}");
            } else {
                assert!(ticks.windows(2).all(|w| w[0] + w[1] == 1), "{ticks:?}");
            }
        }
    }

    #[test]
    fn a_half_rate_simulation_blends_halfway_between_ticks() {
        let mut ticker = Ticker::default();
        let blends: Vec<f32> = (0..6).map(|f| ticker.advance(f64::from(f) / 60.0, 30.0).1).collect();
        for w in blends.windows(2) {
            assert!(((w[1] - w[0]).abs() - 0.5).abs() < 1e-3, "{blends:?}");
        }
        // A long stall is skipped rather than replayed.
        assert_eq!(ticker.advance(100.0, 30.0).0, MAX_TICKS);
    }

    #[test]
    #[ignore]
    fn renders_every_shader() {
        let dir = std::env::var_os("SHADES_RENDER")
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("shaders").into_os_string());
        let out = std::env::var_os("SHADES_RENDER_OUT").unwrap_or_else(|| std::env::temp_dir().into_os_string());
        let palette = match std::env::var_os("SHADES_RENDER_PALETTE") {
            Some(path) => std::fs::read_to_string(path).unwrap(),
            None => DEFAULT_PALETTE.to_string(),
        };
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "frag"))
            .collect();
        paths.sort();
        let egl = unsafe { egl::DynamicInstance::<egl::EGL1_4>::load_required() }.unwrap();
        let display = unsafe { egl.get_display(egl::DEFAULT_DISPLAY) }.unwrap();
        let mut gfx = Gfx::setup(egl, display, egl::PBUFFER_BIT, &paths, &palette).unwrap();
        let logical = (960, 600);
        let inputs = Inputs::rest(logical);
        for idx in 0..paths.len() {
            gfx.ensure(idx);
        }
        let name = |i: usize| Path::new(&paths[i]).file_stem().unwrap().to_string_lossy().into_owned();
        // SHADES_RENDER_SECONDS runs each one that long first, at 60 fps, so
        // that simulations have something to show.
        let seconds: f32 = std::env::var("SHADES_RENDER_SECONDS").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0);
        // Each shader alone, at its own scale, then a crossfade into the next one.
        for idx in 0..paths.len() {
            let next = (idx + 1) % paths.len();
            for (label, scene) in [
                ("", Scene { current: (idx, 20.0), incoming: None }),
                ("-fade", Scene { current: (idx, 20.0), incoming: Some((next, 20.0, 0.4)) }),
            ] {
                let view = View { key: 0, logical, scaling: true };
                let size = gfx.render_size(idx, view);
                let dest = unsafe { target(&gfx.gl, logical, glow::RGBA8, glow::UNSIGNED_BYTE, glow::LINEAR, glow::CLAMP_TO_EDGE).unwrap() };
                let mut scene = scene;
                for frame in 0..(seconds * 60.0) as u32 {
                    scene.current.1 = frame as f32 / 60.0;
                    if let Some(next) = &mut scene.incoming {
                        next.1 = frame as f32 / 60.0;
                    }
                    gfx.compose(view, (Some(dest.fbo), logical), &scene, &inputs).unwrap();
                }
                gfx.compose(view, (Some(dest.fbo), logical), &scene, &inputs).unwrap();
                let mut px = vec![0u8; (logical.0 * logical.1 * 4) as usize];
                unsafe {
                    gfx.gl.read_pixels(0, 0, logical.0, logical.1, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px)));
                }
                let file = Path::new(&out).join(format!("{}{label}.png", name(idx)));
                write_png(&file, logical, &px);
                eprintln!("{} {:?} -> {}", name(idx), size, file.display());
            }
        }
    }

    /// A simulation keeps its state from frame to frame while its shader is
    /// shown, and every frame runs its steps: the counter below goes up by
    /// two per frame. Needs EGL_PLATFORM=surfaceless; run with `--ignored`.
    #[test]
    #[ignore]
    fn state_persists_while_shown() {
        let dir = std::env::temp_dir().join(format!("shades-state-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("counter.frag");
        std::fs::write(
            &path,
            "// @state scale=4 steps=2\n\
             void mainState(out vec4 s, in vec2 fc) { s = vec4(float(iStep) + 1.0, 0.0, 0.0, 1.0); }\n\
             void mainImage(out vec4 c, in vec2 fc) { c = vec4(texture(iState, fc / iResolution.xy).r / 100.0, 0.0, 0.0, 1.0); }\n",
        )
        .unwrap();
        let egl = unsafe { egl::DynamicInstance::<egl::EGL1_4>::load_required() }.unwrap();
        let display = unsafe { egl.get_display(egl::DEFAULT_DISPLAY) }.unwrap();
        let mut gfx = Gfx::setup(egl, display, egl::PBUFFER_BIT, std::slice::from_ref(&path), DEFAULT_PALETTE).unwrap();
        gfx.ensure(0);
        let logical = (64, 64);
        let view = View { key: 0, logical, scaling: false };
        let inputs = Inputs::rest(logical);
        let dest = unsafe { target(&gfx.gl, logical, glow::RGBA8, glow::UNSIGNED_BYTE, glow::LINEAR, glow::CLAMP_TO_EDGE).unwrap() };
        for frame in 1..=2u8 {
            let scene = Scene { current: (0, 1.0 + f32::from(frame) / 60.0), incoming: None };
            gfx.compose(view, (Some(dest.fbo), logical), &scene, &inputs).unwrap();
            let mut px = [0u8; 4];
            unsafe {
                gfx.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(dest.fbo));
                gfx.gl.read_pixels(32, 32, 1, 1, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px)));
            }
            // Each step writes its count + 1, so after `frame` frames the state holds 2 * frame.
            let want = (2.0 * frame as f32 / 100.0 * 255.0).round() as i32;
            assert!((px[0] as i32 - want).abs() <= 1, "frame {frame}: red {} want {want}", px[0]);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Looks for snaps: replays a tap, a long press and a drag into every shader
    /// at 60 fps, and measures how much the *effect* of the input (the frame
    /// with it minus the frame without) changes from one frame to the next. A
    /// smooth effect changes a little at a time; one that is cut off shows as a
    /// single large step. Simulations are left out: they are chaotic.
    /// Needs EGL_PLATFORM=surfaceless; run with `--ignored`.
    #[test]
    #[ignore]
    fn input_effects_do_not_snap() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("shaders");
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "frag"))
            .filter(|p| !std::fs::read_to_string(p).unwrap().contains("// @state"))
            .collect();
        paths.sort();
        if let Ok(only) = std::env::var("SHADES_PROBE") {
            paths.retain(|p| only.split(',').any(|n| p.file_stem().unwrap() == n));
        }
        let egl = unsafe { egl::DynamicInstance::<egl::EGL1_4>::load_required() }.unwrap();
        let display = unsafe { egl.get_display(egl::DEFAULT_DISPLAY) }.unwrap();
        let mut gfx = Gfx::setup(egl, display, egl::PBUFFER_BIT, &paths, DEFAULT_PALETTE).unwrap();
        let logical = (320, 200);
        let view = View { key: 0, logical, scaling: false };
        let dest = unsafe { target(&gfx.gl, logical, glow::RGBA8, glow::UNSIGNED_BYTE, glow::LINEAR, glow::CLAMP_TO_EDGE).unwrap() };
        let render = |gfx: &mut Gfx, idx: usize, time: f32, inputs: &Inputs| {
            gfx.compose(view, (Some(dest.fbo), logical), &Scene { current: (idx, time), incoming: None }, inputs).unwrap();
            let mut px = vec![0u8; (logical.0 * logical.1 * 4) as usize];
            unsafe {
                gfx.gl.read_pixels(0, 0, logical.0, logical.1, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px)));
            }
            px
        };
        let mut worst_overall = Vec::new();
        for idx in 0..paths.len() {
            gfx.ensure(idx);
            let name = paths[idx].file_stem().unwrap().to_string_lossy().into_owned();
            for scenario in ["tap", "hold", "drag"] {
                let start = Instant::now();
                let mut input = input::Input::new(start);
                let rest = Inputs::rest(logical);
                let mut before: Option<Vec<i16>> = None;
                let (mut worst, mut at, mut peak) = (0.0f64, 0.0, 0.0f64);
                for f in 0..600u32 {
                    let secs = f64::from(f) / 60.0;
                    let now = start + Duration::from_secs_f64(secs);
                    let from = [140.0, 90.0];
                    if f == 30 {
                        input.press(from, now, false);
                    }
                    if scenario == "drag" && (31..60).contains(&f) {
                        input.motion([from[0] + (f - 30) as f32 * 3.0, from[1] + (f - 30) as f32]);
                    }
                    let up = match scenario { "tap" => 33, "hold" => 90, _ => 60 };
                    if f == up {
                        input.release(now);
                    }
                    input.frame(now, [160.0, 100.0]);
                    let inputs = Inputs { pointer: Pointer::new(start).uniforms(logical, start), events: input.uniforms(now), sky: rest.sky };
                    let time = 20.0 + secs as f32;
                    let with = render(&mut gfx, idx, time, &inputs);
                    let without = render(&mut gfx, idx, time, &rest);
                    let effect: Vec<i16> = with.iter().zip(&without).map(|(a, b)| i16::from(*a) - i16::from(*b)).collect();
                    // Mean change over the busiest hundredth of the picture, so
                    // that a small effect counts as much as a wide one.
                    let top = |v: &mut Vec<u16>| {
                        v.sort_unstable_by(|a, b| b.cmp(a));
                        let n = v.len() / 100;
                        v[..n].iter().map(|&x| f64::from(x)).sum::<f64>() / n as f64
                    };
                    peak = peak.max(top(&mut effect.iter().map(|x| x.unsigned_abs()).collect()));
                    if let Some(before) = before.as_ref().filter(|_| f > up + 1) {
                        let step = top(&mut effect.iter().zip(before).map(|(a, b)| a.abs_diff(*b)).collect());
                        if step > worst {
                            (worst, at) = (step, secs - f64::from(up) / 60.0);
                        }
                    }
                    before = Some(effect);
                }
                eprintln!("{name:<13}{scenario:<6} effect {peak:6.1}  largest step {worst:6.1} at {at:4.2} s after release");
                worst_overall.push((worst, format!("{name} {scenario}")));
            }
        }
        worst_overall.sort_by(|a, b| b.0.total_cmp(&a.0));
        eprintln!("worst: {:?}", &worst_overall[..worst_overall.len().min(8)]);
    }

    /// Writes RGBA rows (bottom row first, as GL reads them) as a PNG, via python.
    fn write_png(path: &Path, size: (i32, i32), rgba: &[u8]) {
        let ppm = path.with_extension("ppm");
        let mut data = format!("P6\n{} {}\n255\n", size.0, size.1).into_bytes();
        for row in rgba.chunks((size.0 * 4) as usize).rev() {
            for px in row.chunks(4) {
                data.extend_from_slice(&px[..3]);
            }
        }
        std::fs::write(&ppm, data).unwrap();
        let script = "import sys,zlib,struct\nd=open(sys.argv[1],'rb').read().split(b'\\n',3)\nw,h=map(int,d[1].split());p=d[3]\nraw=b''.join(b'\\0'+p[y*w*3:(y+1)*w*3] for y in range(h))\nc=lambda t,b:struct.pack('>I',len(b))+t+b+struct.pack('>I',zlib.crc32(t+b))\nopen(sys.argv[2],'wb').write(b'\\x89PNG\\r\\n\\x1a\\n'+c(b'IHDR',struct.pack('>IIBBBBB',w,h,8,2,0,0,0))+c(b'IDAT',zlib.compress(raw))+c(b'IEND',b''))";
        let status = std::process::Command::new("python3").args(["-I", "-c", script]).arg(&ppm).arg(path).status().unwrap();
        assert!(status.success());
        std::fs::remove_file(ppm).unwrap();
    }
}
