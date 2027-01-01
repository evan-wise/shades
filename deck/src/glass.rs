//! The glass of every card, drawn behind them all in one go with OpenGL ES. What
//! it is made of comes from the styles: see `.glass` in style.css.

use std::cell::{Cell, RefCell};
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

struct Gl {
    gl: glow::Context,
    program: glow::Program,
    array: glow::VertexArray,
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
                    g.gl.delete_program(g.program);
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

impl Gl {
    fn new() -> Result<Self> {
        // SAFETY: GTK has an EGL context current, and the functions it hands out
        // live as long as the library, which is kept.
        unsafe {
            let egl = khronos_egl::DynamicInstance::<khronos_egl::EGL1_4>::load_required()?;
            let gl = glow::Context::from_loader_function(|name| {
                egl.get_proc_address(name).map_or(std::ptr::null(), |p| p as *const _)
            });
            let program = gl.create_program()?;
            for (kind, source) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, include_str!("glass.frag"))] {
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
            let array = gl.create_vertex_array()?;
            Ok(Gl { gl, program, array, _egl: egl })
        }
    }

    fn draw(&self, scene: &Scene, swatches: &gtk4::Box, area: &gtk4::GLArea) {
        let unit = area.scale_factor() as f32;
        let (w, h) = (area.width() as f32 * unit, area.height() as f32 * unit);
        let colors: Vec<gdk::RGBA> =
            std::iter::successors(swatches.first_child(), |w| w.next_sibling()).map(|w| w.color()).collect();
        let [tints @ .., pane, focus, shade] = colors.as_slice() else { return };
        let gl = &self.gl;
        // SAFETY: GTK has made the context current and bound the area's buffer.
        unsafe {
            gl.clear_color(
                shade.red() * shade.alpha() * scene.shade.get(),
                shade.green() * shade.alpha() * scene.shade.get(),
                shade.blue() * shade.alpha() * scene.shade.get(),
                shade.alpha() * scene.shade.get(),
            );
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.array));
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            let at = |name: &str| gl.get_uniform_location(self.program, name);
            let flat: Vec<f32> = tints.iter().flat_map(|c| [c.red(), c.green(), c.blue()]).collect();
            gl.uniform_3_f32_slice(at("uTint").as_ref(), &flat);
            gl.uniform_3_f32(at("uBase").as_ref(), pane.red(), pane.green(), pane.blue());
            gl.uniform_2_f32(at("uAlpha").as_ref(), pane.alpha(), focus.alpha());
            gl.uniform_1_f32(at("uTime").as_ref(), scene.time.get());
            gl.uniform_1_f32(at("uUnit").as_ref(), unit);
            gl.uniform_1_f32(at("uHeight").as_ref(), h);
            for card in scene.panes.borrow().iter() {
                let (pose, (x, y)) = (card.pose, card.rest.center());
                let (x, y) = ((x + pose.x) * unit, (y + pose.y) * unit);
                let (c, s) = (pose.angle.cos(), pose.angle.sin());
                let (hw, hh) = (card.rest.w / 2.0 + MARGIN, card.rest.h / 2.0 + MARGIN);
                let grow = pose.scale * unit;
                let (bw, bh) = ((hw * c.abs() + hh * s.abs()) * grow, (hw * s.abs() + hh * c.abs()) * grow);
                let clip = |x: f32, y: f32| (x / w * 2.0 - 1.0, 1.0 - y / h * 2.0);
                let ((l, t), (r, b)) = (clip(x - bw, y - bh), clip(x + bw, y + bh));
                gl.uniform_4_f32(at("uBox").as_ref(), l, b, r, t);
                gl.uniform_2_f32(at("uCenter").as_ref(), x, y);
                gl.uniform_2_f32(at("uHalf").as_ref(), card.rest.w / 2.0, card.rest.h / 2.0);
                gl.uniform_2_f32(at("uTurn").as_ref(), c, s);
                gl.uniform_1_f32(at("uScale").as_ref(), pose.scale);
                gl.uniform_1_f32(at("uFocus").as_ref(), card.focus);
                gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            }
            gl.disable(glow::BLEND);
            gl.bind_vertex_array(None);
            gl.use_program(None);
        }
    }
}
