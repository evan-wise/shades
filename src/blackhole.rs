//! Light paths around a Schwarzschild black hole, solved once for
//! `blackhole.frag`.
//!
//! Units are G = c = 1 with the horizon radius rs = 2M = 1. The hole is
//! spherically symmetric, so every light ray stays in a plane through its
//! center, and seen from a camera at a fixed distance its whole path depends
//! only on its impact parameter b. In that plane u = 1/r obeys
//!
//!     u'' = -u + 3/2 u^2        (derivatives by the azimuth phi)
//!
//! so a two-dimensional table of u(b, phi) answers, for any camera direction
//! and any disk inclination, where a pixel's ray crosses the disk. The shader
//! then does no integration at all.

use std::f64::consts::PI;

/// Columns: samples of phi from 0 (the camera) to PHI_MAX. That is enough for
/// the direct image of the disk and two higher-order ones.
pub const WIDTH: usize = 256;
/// Rows: rays, packed densely around the critical impact parameter.
pub const HEIGHT: usize = 512;
const PHI_MAX: f64 = 3.0 * PI;
const CAMERA: f64 = 30.0;
/// The innermost stable circular orbit, and where the drawn disk ends.
const R_IN: f64 = 3.0;
const R_OUT: f64 = 14.0;
/// Rays with a smaller impact parameter fall in: 3/2 sqrt(3).
const B_CRITICAL: f64 = 2.598076211353316;
/// Scale of the row spacing around B_CRITICAL.
const EPS: f64 = 1e-3;
/// Widest angle from the hole's center that the table covers.
const MAX_ANGLE: f64 = PI / 3.0;

fn row_coordinate(b: f64) -> f64 {
    let d = b - B_CRITICAL;
    d.signum() * (d.abs() / EPS).ln_1p()
}

fn impact_parameter(t: f64) -> f64 {
    B_CRITICAL + t.signum() * EPS * t.abs().exp_m1()
}

fn row_range() -> (f64, f64) {
    let b_max = CAMERA * MAX_ANGLE.sin() / (1.0 - 1.0 / CAMERA).sqrt();
    (row_coordinate(0.01), row_coordinate(b_max))
}

/// GLSL constants describing the table's layout.
pub fn glsl_constants() -> String {
    let (lo, hi) = row_range();
    [
        ("CAMERA", CAMERA),
        ("R_IN", R_IN),
        ("R_OUT", R_OUT),
        ("B_CRITICAL", B_CRITICAL),
        ("EPS", EPS),
        ("ROW_LO", lo),
        ("ROW_HI", hi),
        ("PHI_MAX", PHI_MAX),
    ]
    .map(|(name, value)| format!("const float BH_{name} = {value:.9};\n"))
    .concat()
}

struct Ray {
    /// u at each column; 1 once captured, 0 once escaped.
    u: [f32; WIDTH],
    /// The azimuth at which the ray leaves to infinity, if it does.
    exit: Option<f64>,
}

/// Integrates one ray backwards from the camera (fourth-order Runge-Kutta).
fn trace(b: f64) -> Ray {
    const SUBSTEPS: usize = 8;
    let h = PHI_MAX / ((WIDTH - 1) * SUBSTEPS) as f64;
    let u0 = 1.0 / CAMERA;
    // The angle between the ray and the hole's center, for a static observer.
    let sin = (b * u0 * (1.0 - u0).sqrt()).min(1.0);
    let mut u = u0;
    let mut v = u0 * (1.0 - u0).sqrt() * (1.0 - sin * sin).sqrt() / sin;
    let accel = |u: f64| 1.5 * u * u - u;
    let mut ray = Ray { u: [0.0; WIDTH], exit: None };
    let mut captured = false;
    // Past the last column, keep going until the ray's fate is known.
    for step in 0..(WIDTH - 1) * SUBSTEPS * 4 {
        if step % SUBSTEPS == 0 && step / SUBSTEPS < WIDTH {
            ray.u[step / SUBSTEPS] = if captured { 1.0 } else { u as f32 };
        }
        if captured || ray.exit.is_some() {
            if step / SUBSTEPS >= WIDTH {
                break;
            }
            continue;
        }
        let (k1u, k1v) = (v, accel(u));
        let (k2u, k2v) = (v + 0.5 * h * k1v, accel(u + 0.5 * h * k1u));
        let (k3u, k3v) = (v + 0.5 * h * k2v, accel(u + 0.5 * h * k2u));
        let (k4u, k4v) = (v + h * k3v, accel(u + h * k3u));
        let next = u + h / 6.0 * (k1u + 2.0 * k2u + 2.0 * k3u + k4u);
        v += h / 6.0 * (k1v + 2.0 * k2v + 2.0 * k3v + k4v);
        if next <= 0.0 {
            ray.exit = Some(h * (step as f64 + u / (u - next)));
            u = 0.0;
        } else {
            captured = next >= 1.0;
            u = next;
        }
    }
    ray
}

/// Radiated flux of a thin disk at each of `n` radii from R_IN to R_OUT, as a
/// fraction of the peak (Page & Thorne 1974, without rotation of the hole).
fn disk_flux(n: usize) -> Vec<f64> {
    const M: f64 = 0.5;
    // Energy, angular momentum and angular velocity of circular orbits.
    let energy = |r: f64| (1.0 - 2.0 * M / r) / (1.0 - 3.0 * M / r).sqrt();
    let momentum = |r: f64| (M * r).sqrt() / (1.0 - 3.0 * M / r).sqrt();
    let omega = |r: f64| (M / (r * r * r)).sqrt();
    let binding = |r: f64| energy(r) - omega(r) * momentum(r);

    let step = (R_OUT - R_IN) / (n - 1) as f64;
    let (mut integral, mut flux) = (0.0, vec![0.0; n]);
    for (i, out) in flux.iter_mut().enumerate().skip(1) {
        const PARTS: usize = 64;
        let dr = step / PARTS as f64;
        for j in 0..PARTS {
            let a = R_IN + step * (i - 1) as f64 + dr * j as f64;
            integral += binding(a + 0.5 * dr) * (momentum(a + dr) - momentum(a));
        }
        let r = R_IN + step * i as f64;
        let shear = 1.5 * omega(r) / r; // -dOmega/dr
        *out = shear / (binding(r) * binding(r)) * integral / r;
    }
    let peak = flux.iter().fold(0.0, |a: f64, &b| a.max(b));
    flux.iter().map(|f| f / peak).collect()
}

/// The table as RGBA floats, row by row: R is u, G the ray's exit azimuth and
/// B the disk's flux by column (radius).
pub fn table() -> Vec<f32> {
    let (lo, hi) = row_range();
    let flux = disk_flux(WIDTH);
    let mut data = Vec::with_capacity(WIDTH * HEIGHT * 4);
    for row in 0..HEIGHT {
        let b = impact_parameter(lo + (hi - lo) * row as f64 / (HEIGHT - 1) as f64);
        let ray = trace(b);
        // Only rays outside B_CRITICAL escape, and the shader only asks them.
        let exit = ray.exit.unwrap_or(4.0 * PHI_MAX) as f32;
        for (u, f) in ray.u.iter().zip(&flux) {
            data.extend_from_slice(&[*u, exit, *f as f32, 0.0]);
        }
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn critical_impact_parameter_separates_capture_from_escape() {
        assert!(trace(B_CRITICAL - 0.001).exit.is_none());
        assert!(trace(B_CRITICAL + 0.001).exit.is_some());
    }

    #[test]
    fn weak_deflection_matches_einstein() {
        // A straight ray would leave at pi - psi; gravity bends it by about
        // 2 rs / b in all, less the part behind the camera.
        let b = 20.0;
        let psi = (b / CAMERA * (1.0 - 1.0 / CAMERA).sqrt()).asin();
        let bend = trace(b).exit.unwrap() - (PI - psi);
        let expected = (1.0 + psi.cos()) / b; // first order, from a finite distance
        assert!((bend / expected - 1.0).abs() < 0.1, "{bend} vs {expected}");
    }

    #[test]
    fn disk_is_dark_at_its_inner_edge_and_peaks_near_4_8_rs() {
        let flux = disk_flux(1101);
        assert_eq!(flux[0], 0.0);
        let peak = flux.iter().position(|&f| f == 1.0).unwrap();
        let r = R_IN + (R_OUT - R_IN) * peak as f64 / 1100.0;
        assert!((r - 4.776).abs() < 0.05, "{r}"); // 9.55 M
    }

    #[test]
    fn table_has_the_advertised_size() {
        let t = table();
        assert_eq!(t.len(), WIDTH * HEIGHT * 4);
        assert!(t.iter().all(|v| v.is_finite()));
        let (lo, hi) = row_range();
        assert!((impact_parameter(lo) - 0.01).abs() < 1e-9 && hi > 0.0);
    }
}
