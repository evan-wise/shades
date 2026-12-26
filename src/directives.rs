//! Directives: comment lines in a shader that ask the host for more than one
//! image pass. Each is `// @name arguments`, anywhere in the file:
//!
//! - `// @scale 0.5`: render at this fraction of the output, which the
//!   compositor stretches back up (needs wp_viewporter; else full size).
//! - `// @fps 30`: frame rate cap for this shader.
//! - `// @idle 30`: a lower cap for while no one is interacting with it.
//! - `// @state scale=4 steps=8 [fmt=32] [rate=30]`: a simulation state at 1/4
//!   of the output, `steps` passes per tick and `rate` ticks a second (default
//!   60), whatever the frame rate; `fmt=32` for RGBA32F, else RGBA16F.
//! - `// @state size=384x8 steps=1 [fmt=32]`: the same at a fixed size.
//! - `// @points n=384 k=8 [blend=alpha]`: draws n*k points after the image,
//!   added to it, or blended over it with `blend=alpha`.

/// Limits, so that a shader cannot ask for more GPU memory or work than a
/// wallpaper should take. The shipped shaders are far inside them.
pub const MAX_STEPS: u32 = 64;
pub const MAX_RATE: u32 = 240;
const DEFAULT_RATE: u32 = 60;
pub const MAX_DIVIDE: u32 = 64;
pub const MAX_STATE_SIDE: i32 = 4096;
pub const MAX_STATE_TEXELS: i64 = 1 << 21;
pub const MAX_POINTS: u32 = 1 << 18;
pub const MAX_PER_PARTICLE: u32 = 256;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Directives {
    /// Render size as a fraction of the output.
    pub scale: f32,
    pub fps: Option<f64>,
    pub idle: Option<f64>,
    pub state: Option<State>,
    pub points: Option<Points>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct State {
    pub size: StateSize,
    pub steps: u32,
    /// Ticks (of `steps` passes) per second.
    pub rate: u32,
    /// RGBA32F rather than RGBA16F.
    pub full: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StateSize {
    /// The output size divided by this.
    Divide(u32),
    Fixed(i32, i32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Points {
    pub count: u32,
    /// Points per particle (history rows).
    pub per_particle: u32,
    /// Blended over the image by alpha, rather than added to it.
    pub alpha: bool,
}

impl Default for Directives {
    fn default() -> Self {
        Directives { scale: 1.0, fps: None, idle: None, state: None, points: None }
    }
}

/// Reads the directives of a shader source. An error names the bad line.
pub fn parse(src: &str) -> Result<Directives, String> {
    let mut d = Directives::default();
    for line in src.lines() {
        let Some(rest) = line.trim_start().strip_prefix("// @") else { continue };
        let mut words = rest.split_whitespace();
        let name = words.next().unwrap_or_default();
        let args: Vec<&str> = words.collect();
        let bad = || format!("bad directive: {}", line.trim());
        match name {
            "scale" => {
                d.scale = one(&args).and_then(|v| v.parse().ok()).ok_or_else(bad)?;
                if !(d.scale > 0.0 && d.scale <= 1.0) {
                    return Err(bad());
                }
            }
            "fps" | "idle" => {
                let fps: f64 = one(&args).and_then(|v| v.parse().ok()).ok_or_else(bad)?;
                if !(fps > 0.0 && fps.is_finite()) {
                    return Err(bad());
                }
                *(if name == "fps" { &mut d.fps } else { &mut d.idle }) = Some(fps);
            }
            "state" => d.state = Some(state(&args).ok_or_else(bad)?),
            "points" => d.points = Some(points(&args).ok_or_else(bad)?),
            _ => return Err(format!("unknown directive: {}", line.trim())),
        }
    }
    Ok(d)
}

fn one<'a>(args: &[&'a str]) -> Option<&'a str> {
    match args {
        [v] => Some(v),
        _ => None,
    }
}

/// The value of `key=value` among `args`.
fn value<'a>(args: &[&'a str], key: &str) -> Option<&'a str> {
    args.iter().find_map(|a| a.strip_prefix(key)?.strip_prefix('='))
}

fn state(args: &[&str]) -> Option<State> {
    let steps = value(args, "steps").map_or(Some(1), |v| v.parse().ok().filter(|&n| (1..=MAX_STEPS).contains(&n)))?;
    let rate = value(args, "rate")
        .map_or(Some(DEFAULT_RATE), |v| v.parse().ok().filter(|&n| (1..=MAX_RATE).contains(&n)))?;
    let full = match value(args, "fmt") {
        None | Some("16") => false,
        Some("32") => true,
        _ => return None,
    };
    let size = match (value(args, "scale"), value(args, "size")) {
        (Some(n), None) => StateSize::Divide(n.parse().ok().filter(|&n| (1..=MAX_DIVIDE).contains(&n))?),
        (None, Some(wh)) => {
            let (w, h) = wh.split_once('x')?;
            let (w, h): (i32, i32) = (w.parse().ok()?, h.parse().ok()?);
            let texels = i64::from(w) * i64::from(h);
            let fits = (1..=MAX_STATE_SIDE).contains(&w)
                && (1..=MAX_STATE_SIDE).contains(&h)
                && texels <= MAX_STATE_TEXELS;
            if !fits {
                return None;
            }
            StateSize::Fixed(w, h)
        }
        _ => return None,
    };
    Some(State { size, steps, rate, full })
}

fn points(args: &[&str]) -> Option<Points> {
    let count: u32 = value(args, "n")?.parse().ok().filter(|&n| (1..=MAX_POINTS).contains(&n))?;
    let per_particle = value(args, "k")
        .map_or(Some(1), |v| v.parse().ok().filter(|&k| (1..=MAX_PER_PARTICLE).contains(&k)))?;
    if u64::from(count) * u64::from(per_particle) > u64::from(MAX_POINTS) {
        return None;
    }
    let alpha = match value(args, "blend") {
        None | Some("add") => false,
        Some("alpha") => true,
        _ => return None,
    };
    Some(Points { count, per_particle, alpha })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_shaders_have_the_defaults() {
        assert_eq!(parse("void mainImage() {}").unwrap(), Directives::default());
    }

    #[test]
    fn reads_scale_and_fps() {
        let d = parse("// @scale 0.5\n// @fps 30\n").unwrap();
        assert_eq!((d.scale, d.fps), (0.5, Some(30.0)));
        assert_eq!(parse("// @idle 24\n").unwrap().idle, Some(24.0));
        assert!(parse("// @scale 0\n").is_err());
        assert!(parse("// @scale 1.5\n").is_err());
        assert!(parse("// @fps -3\n").is_err());
    }

    #[test]
    fn reads_both_kinds_of_state() {
        let scaled = parse("// @state scale=4 steps=8\n").unwrap().state.unwrap();
        assert_eq!(scaled, State { size: StateSize::Divide(4), steps: 8, rate: 60, full: false });
        let fixed = parse("// @state size=384x8 steps=1 fmt=32\n").unwrap().state.unwrap();
        assert_eq!(fixed, State { size: StateSize::Fixed(384, 8), steps: 1, rate: 60, full: true });
        let slow = parse("// @state scale=4 rate=30\n").unwrap().state.unwrap();
        assert_eq!(slow.rate, 30);
        assert!(parse("// @state scale=4 rate=0\n").is_err());
        assert!(parse("// @state steps=1\n").is_err());
        assert!(parse("// @state scale=2 size=4x4\n").is_err());
        assert!(parse("// @state scale=2 fmt=8\n").is_err());
        assert!(parse("// @state size=100000x2 steps=1\n").is_err());
        assert!(parse("// @state size=4096x4096 steps=1\n").is_err());
        assert!(parse("// @state scale=2 steps=1000\n").is_err());
        assert!(parse("// @state scale=0\n").is_err());
    }

    #[test]
    fn reads_points() {
        let d = parse("// @points n=384 k=8\n").unwrap();
        assert_eq!(d.points, Some(Points { count: 384, per_particle: 8, alpha: false }));
        assert_eq!(parse("// @points n=5\n").unwrap().points.unwrap().per_particle, 1);
        let b = parse("// @points n=2049 k=41 blend=alpha\n").unwrap().points.unwrap();
        assert_eq!((b.count, b.per_particle, b.alpha), (2049, 41, true));
        assert!(parse("// @points k=8\n").is_err());
        assert!(parse("// @points n=5 blend=mul\n").is_err());
        assert!(parse("// @points n=1000000 k=1\n").is_err());
        assert!(parse("// @points n=2049 k=257\n").is_err());
        assert!(parse("// @points n=2049 k=200\n").is_err());
    }

    #[test]
    fn unknown_directives_are_errors() {
        assert!(parse("// @sclae 0.5\n").is_err());
        // Only lines that start a comment count.
        assert_eq!(parse("x = 1; // @scale 0.5\n").unwrap(), Directives::default());
    }
}
