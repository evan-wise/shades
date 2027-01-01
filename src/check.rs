//! `shades --check`: whether a shader is fit to show, for programs that write
//! them (`shades-forge`). It has to compile, draw a picture that is not flat,
//! move, and fit the frame budget. The reason it isn't goes to stderr.
//!
//! Frames grow from tiny to full size, and it gives up at the first slow one,
//! because a shader that takes seconds on the GPU can take the desktop with it.
//! One that never ends can't be caught from in here: check on the software
//! renderer first (LIBGL_ALWAYS_SOFTWARE=1), under a timeout.

use std::time::Instant;

use glow::HasContext;
use khronos_egl as egl;

use crate::gfx::{Gfx, Inputs, View, DEFAULT_PALETTE};
use crate::{Args, Result, Scene};

/// The size pictures are judged at.
const LOOK: (i32, i32) = (320, 200);
/// Frames timed at each size. The quickest one counts.
const TRIES: usize = 8;
/// Slowest frame, in ms, before a larger size is tried.
const STEP_LIMIT: f64 = 60.0;
/// Hopelessly slow frames before the rest are skipped. One or two prove nothing:
/// the first draw can wait for the driver, and any of them for other programs.
const STALLS: usize = 3;
/// Most of the frame budget a frame may take.
const SHARE: f64 = 0.3;
/// Least standard deviation of brightness in a picture, in 8-bit steps.
const LEAST_DETAIL: f64 = 2.0;
/// Least mean change between pictures some seconds apart.
const LEAST_CHANGE: f64 = 0.15;

pub fn run(args: &Args) -> Result<()> {
    let [path] = args.shaders.as_slice() else { return Err("--check takes one --shader".into()) };
    let palette = args.palette.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
    let egl = unsafe { egl::DynamicInstance::<egl::EGL1_4>::load_required() }
        .map_err(|e| format!("cannot load libEGL: {e}"))?;
    let display = unsafe { egl.get_display(egl::DEFAULT_DISPLAY) }
        .ok_or("no EGL display (headless Mesa: set EGL_PLATFORM=surfaceless)")?;
    let palette = palette.as_deref().unwrap_or(DEFAULT_PALETTE);
    let mut gfx = Gfx::setup(egl, display, egl::PBUFFER_BIT, std::slice::from_ref(path), palette)?;
    let renderer = unsafe { gfx.gl.get_parameter_string(glow::RENDERER) };
    let software = renderer.contains("llvmpipe") || renderer.contains("softpipe");

    let (w, h) = args.bench_size;
    let mut ms = 0.0;
    for shrink in [32, 8, 2, 1] {
        if software && shrink < 8 {
            break;
        }
        ms = quickest(&mut gfx, ((w / shrink).max(1), (h / shrink).max(1)))?;
        if !software && ms > STEP_LIMIT {
            return Err(format!("too slow: {ms:.0} ms a frame at 1/{shrink} size").into());
        }
    }
    let limit = 1000.0 / args.fps * SHARE;
    if !software && ms > limit {
        return Err(format!("too slow: {ms:.1} ms a frame at {w}x{h}; the limit is {limit:.1}").into());
    }

    let first = picture(&mut gfx, 3.0)?;
    let second = picture(&mut gfx, 9.0)?;
    let detail = deviation(&first).max(deviation(&second));
    if detail < LEAST_DETAIL {
        return Err(format!("nearly blank: brightness varies by {detail:.1} of 255").into());
    }
    let change = first.iter().zip(&second).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / first.len() as f64;
    if change < LEAST_CHANGE {
        return Err(format!("it does not move: pictures 6 s apart differ by {change:.2} of 255").into());
    }
    println!("ok {ms:.2} ms at {w}x{h} ({renderer}), detail {detail:.1}, change {change:.1}");
    Ok(())
}

fn scene(time: f32) -> Scene {
    Scene { current: (0, time), incoming: None }
}

/// Wall-clock ms of the quickest whole frame at a size.
fn quickest(gfx: &mut Gfx, size: (i32, i32)) -> Result<f64> {
    let view = View { key: 0, logical: size, scaling: true };
    let target = gfx.canvas(size)?;
    let inputs = Inputs::rest(size);
    let (mut best, mut stalls) = (f64::INFINITY, 0);
    for frame in 0..TRIES {
        let start = Instant::now();
        gfx.compose(view, (Some(target.fbo), size), &scene(frame as f32 / 60.0), &inputs)?;
        unsafe { gfx.gl.finish() };
        let ms = start.elapsed().as_secs_f64() * 1e3;
        best = best.min(ms);
        stalls += usize::from(ms > STEP_LIMIT * 4.0);
        if stalls == STALLS {
            break;
        }
    }
    gfx.discard(target);
    Ok(best)
}

/// Brightness of each pixel after running up to `time`.
fn picture(gfx: &mut Gfx, time: f32) -> Result<Vec<u8>> {
    let view = View { key: 0, logical: LOOK, scaling: true };
    let target = gfx.canvas(LOOK)?;
    let inputs = Inputs::rest(LOOK);
    let simulated = gfx.program(0).is_some_and(|p| p.dir.state.is_some());
    let frames = if simulated { (time * 30.0) as u32 } else { 0 };
    for frame in (0..=frames).rev() {
        let t = time - frame as f32 / 30.0;
        gfx.compose(view, (Some(target.fbo), LOOK), &scene(t), &inputs)?;
    }
    let mut px = vec![0u8; (LOOK.0 * LOOK.1 * 4) as usize];
    unsafe {
        gfx.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.fbo));
        gfx.gl.read_pixels(0, 0, LOOK.0, LOOK.1, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px)));
    }
    gfx.discard(target);
    Ok(px.chunks_exact(4).map(|p| ((u32::from(p[0]) * 54 + u32::from(p[1]) * 183 + u32::from(p[2]) * 19) >> 8) as u8).collect())
}

fn deviation(px: &[u8]) -> f64 {
    let n = px.len().max(1) as f64;
    let mean = px.iter().map(|&p| f64::from(p)).sum::<f64>() / n;
    (px.iter().map(|&p| (f64::from(p) - mean).powi(2)).sum::<f64>() / n).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deviation_tells_flat_from_detailed() {
        assert_eq!(deviation(&[40; 100]), 0.0);
        let stripes: Vec<u8> = (0..100).map(|i| if i % 2 == 0 { 40 } else { 60 }).collect();
        assert!((deviation(&stripes) - 10.0).abs() < 1e-9);
    }
}
