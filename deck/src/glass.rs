//! The glass of every card, drawn behind them all in one go with OpenGL ES. What
//! it is made of comes from the styles: see `.glass` in style.css.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use glow::HasContext;
use gtk4::prelude::*;
use gtk4::{gdk, glib};

use crate::flight::{Pose, Rect};
use crate::Result;

/// What is around the glass of a card: shadow and brackets.
const MARGIN: f32 = 14.0;

const VERTEX: &str = "#version 300 es
uniform vec4 uBox;
void main() {
    vec2 corner = vec2(gl_VertexID & 1, gl_VertexID >> 1);
    gl_Position = vec4(mix(uBox.xy, uBox.zw, corner), 0.0, 1.0);
}";

/// One card's glass.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pane {
    pub rest: Rect,
    pub pose: Pose,
    pub focus: f32,
}

#[derive(Default)]
struct Scene {
    panes: RefCell<Vec<Pane>>,
    /// How dark the shadow over the desktop is, 0 to 1.
    shade: Cell<f32>,
    time: Cell<f32>,
    gl: RefCell<Option<Gl>>,
}

/// Layout units in one pixel of the liquid, along each side.
const CELL: i32 = 4;

struct Program {
    id: glow::Program,
    at: HashMap<String, glow::UniformLocation>,
}

impl Program {
    fn at(&self, name: &str) -> Option<&glow::UniformLocation> {
        self.at.get(name)
    }
}

/// The liquid's picture, and what it shows.
struct Liquid {
    buffer: glow::Framebuffer,
    picture: glow::Texture,
    size: (i32, i32),
    time: f32,
}

struct Gl {
    gl: glow::Context,
    pane: Program,
    flow: Program,
    array: glow::VertexArray,
    liquid: RefCell<Option<Liquid>>,
    // Keeps the loaded functions valid.
    _egl: khronos_egl::DynamicInstance<khronos_egl::EGL1_4>,
}

pub struct Glass {
    pub area: gtk4::GLArea,
    /// Invisible widgets that have the styles' colors: four accents, the pane, the
    /// pane in focus, and the shade over the desktop.
    pub swatches: gtk4::Box,
    scene: Rc<Scene>,
}

impl Glass {
    /// `failed` is called when there is no OpenGL to draw with.
    pub fn new(failed: impl Fn() + 'static) -> Self {
        let area = gtk4::GLArea::builder().auto_render(false).can_target(false).build();
        area.set_allowed_apis(gdk::GLAPI::GLES);
        area.set_required_version(3, 0);
        let swatches = gtk4::Box::builder().can_target(false).opacity(0.0).build();
        for name in ["tint-1", "tint-2", "tint-3", "tint-4", "pane", "pane-focus", "shade"] {
            let swatch = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
            swatch.add_css_class("glass");
            swatch.add_css_class(name);
            swatches.append(&swatch);
        }
        let scene = Rc::new(Scene::default());
        // Each opening of the deck has a new window, and with it a new context.
        let made = scene.clone();
        area.connect_realize(move |area| {
            area.make_current();
            let gl = match area.error() {
                Some(e) => Err(e.to_string().into()),
                None => Gl::new(),
            };
            match gl {
                Ok(gl) => drop(made.gl.replace(Some(gl))),
                Err(e) => {
                    eprintln!("shades-deck: plain cards instead of glass: {e}");
                    failed();
                }
            }
        });
        let gone = scene.clone();
        area.connect_unrealize(move |area| {
            area.make_current();
            if let Some(g) = gone.gl.take() {
                // SAFETY: made in this context, which is current.
                unsafe {
                    g.gl.delete_program(g.pane.id);
                    g.gl.delete_program(g.flow.id);
                    g.drop_liquid();
                    g.gl.delete_vertex_array(g.array);
                }
            }
        });
        let (shown, colors) = (scene.clone(), swatches.clone());
        area.connect_render(move |area, _| {
            if let Some(gl) = &*shown.gl.borrow() {
                gl.draw(&shown, &colors, area);
            }
            glib::Propagation::Stop
        });
        Glass { area, swatches, scene }
    }

    pub fn show(&self, panes: Vec<Pane>, shade: f32, time: f32) {
        self.scene.panes.replace(panes);
        self.scene.shade.set(shade);
        self.scene.time.set(time);
        self.area.queue_render();
    }
}

impl Program {
    /// A current context is needed.
    unsafe fn new(gl: &glow::Context, fragment: &str) -> Result<Self> {
        let program = gl.create_program()?;
        for (kind, source) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, fragment)] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader).into());
            }
            gl.attach_shader(program, shader);
            gl.delete_shader(shader);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program).into());
        }
        let count = gl.get_program_parameter_i32(program, glow::ACTIVE_UNIFORMS) as u32;
        let at = (0..count).filter_map(|i| {
            let name = gl.get_active_uniform(program, i)?.name;
            let place = gl.get_uniform_location(program, &name)?;
            Some((name.trim_end_matches("[0]").to_string(), place))
        });
        Ok(Program { id: program, at: at.collect() })
    }
}

impl Gl {
    fn new() -> Result<Self> {
        // SAFETY: GTK has an EGL context current, and the functions it hands out
        // live as long as the library, which is kept.
        unsafe {
            let egl = khronos_egl::DynamicInstance::<khronos_egl::EGL1_4>::load_required()?;
            let gl = glow::Context::from_loader_function(|name| {
                egl.get_proc_address(name).map_or(std::ptr::null(), |p| p as *const _)
            });
            let pane = Program::new(&gl, include_str!("glass.frag"))?;
            let flow = Program::new(&gl, include_str!("liquid.frag"))?;
            let array = gl.create_vertex_array()?;
            Ok(Gl { gl, pane, flow, array, liquid: RefCell::new(None), _egl: egl })
        }
    }

    /// In the context that it was made in.
    unsafe fn drop_liquid(&self) {
        if let Some(old) = self.liquid.take() {
            self.gl.delete_framebuffer(old.buffer);
            self.gl.delete_texture(old.picture);
        }
    }

    /// Draws the liquid as it is at `time`, unless that is what there is. Leaves its
    /// own buffer bound. The context must be current.
    unsafe fn flow(&self, screen: (i32, i32), time: f32, tints: &[f32]) -> Result<()> {
        let gl = &self.gl;
        let size = (screen.0 / CELL + 1, screen.1 / CELL + 1);
        if self.liquid.borrow().as_ref().is_none_or(|l| l.size != size) {
            self.drop_liquid();
            let (picture, buffer) = (gl.create_texture()?, gl.create_framebuffer()?);
            gl.bind_texture(glow::TEXTURE_2D, Some(picture));
            for (what, how) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, what, how as i32);
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(buffer));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(picture), 0);
            // Half floats keep slow gradients smooth, but not every GPU draws to them.
            for format in [glow::RGBA16F, glow::RGBA8] {
                let kind = if format == glow::RGBA8 { glow::UNSIGNED_BYTE } else { glow::HALF_FLOAT };
                let none = glow::PixelUnpackData::Slice(None);
                let (w, h) = size;
                gl.tex_image_2d(glow::TEXTURE_2D, 0, format as i32, w, h, 0, glow::RGBA, kind, none);
                if gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE {
                    break;
                }
            }
            self.liquid.replace(Some(Liquid { buffer, picture, size, time: f32::NAN }));
        }
        let mut liquid = self.liquid.borrow_mut();
        let Some(liquid) = liquid.as_mut() else { return Ok(()) };
        if liquid.time != time {
            liquid.time = time;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(liquid.buffer));
            gl.viewport(0, 0, size.0, size.1);
            gl.disable(glow::BLEND);
            gl.use_program(Some(self.flow.id));
            gl.uniform_3_f32_slice(self.flow.at("uTint"), tints);
            gl.uniform_1_f32(self.flow.at("uTime"), time);
            gl.uniform_1_f32(self.flow.at("uCell"), CELL as f32);
            gl.uniform_4_f32(self.flow.at("uBox"), -1.0, -1.0, 1.0, 1.0);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        }
        Ok(())
    }

    fn draw(&self, scene: &Scene, swatches: &gtk4::Box, area: &gtk4::GLArea) {
        let unit = area.scale_factor() as f32;
        let (w, h) = (area.width() as f32 * unit, area.height() as f32 * unit);
        let colors: Vec<gdk::RGBA> =
            std::iter::successors(swatches.first_child(), |w| w.next_sibling()).map(|w| w.color()).collect();
        let [tints @ .., pane, focus, shade] = colors.as_slice() else { return };
        let gl = &self.gl;
        let flat: Vec<f32> = tints.iter().flat_map(|c| [c.red(), c.green(), c.blue()]).collect();
        // SAFETY: GTK has made the context current and bound the area's buffer.
        unsafe {
            gl.bind_vertex_array(Some(self.array));
            gl.active_texture(glow::TEXTURE0);
            if let Err(e) = self.flow((area.width(), area.height()), scene.time.get(), &flat) {
                eprintln!("shades-deck: no liquid: {e}");
            }
            area.attach_buffers();
            gl.viewport(0, 0, w as i32, h as i32);
            gl.clear_color(
                shade.red() * shade.alpha() * scene.shade.get(),
                shade.green() * shade.alpha() * scene.shade.get(),
                shade.blue() * shade.alpha() * scene.shade.get(),
                shade.alpha() * scene.shade.get(),
            );
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.use_program(Some(self.pane.id));
            gl.bind_texture(glow::TEXTURE_2D, self.liquid.borrow().as_ref().map(|l| l.picture));
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            let at = |name: &str| self.pane.at(name);
            gl.uniform_1_i32(at("uLiquid"), 0);
            gl.uniform_2_f32(at("uScreen"), ((area.width() / CELL + 1) * CELL) as f32, ((area.height() / CELL + 1) * CELL) as f32);
            gl.uniform_3_f32_slice(at("uTint"), &flat);
            gl.uniform_3_f32(at("uBase"), pane.red(), pane.green(), pane.blue());
            gl.uniform_2_f32(at("uAlpha"), pane.alpha(), focus.alpha());
            gl.uniform_1_f32(at("uTime"), scene.time.get());
            gl.uniform_1_f32(at("uUnit"), unit);
            gl.uniform_1_f32(at("uHeight"), h);
            for card in scene.panes.borrow().iter() {
                let (pose, (x, y)) = (card.pose, card.rest.center());
                gl.uniform_2_f32(at("uRest"), x, y);
                let (x, y) = ((x + pose.x) * unit, (y + pose.y) * unit);
                let (c, s) = (pose.angle.cos(), pose.angle.sin());
                let (hw, hh) = (card.rest.w / 2.0 + MARGIN, card.rest.h / 2.0 + MARGIN);
                let grow = pose.scale * unit;
                let (bw, bh) = ((hw * c.abs() + hh * s.abs()) * grow, (hw * s.abs() + hh * c.abs()) * grow);
                let clip = |x: f32, y: f32| (x / w * 2.0 - 1.0, 1.0 - y / h * 2.0);
                let ((l, t), (r, b)) = (clip(x - bw, y - bh), clip(x + bw, y + bh));
                gl.uniform_4_f32(at("uBox"), l, b, r, t);
                gl.uniform_2_f32(at("uCenter"), x, y);
                gl.uniform_2_f32(at("uHalf"), card.rest.w / 2.0, card.rest.h / 2.0);
                gl.uniform_2_f32(at("uTurn"), c, s);
                gl.uniform_1_f32(at("uScale"), pose.scale);
                gl.uniform_1_f32(at("uFocus"), card.focus);
                gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            }
            gl.disable(glow::BLEND);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_vertex_array(None);
            gl.use_program(None);
        }
    }
}
