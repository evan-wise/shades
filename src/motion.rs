//! A damped spring, integrated exactly, so that how something moves does not
//! depend on the frame rate. Everything that eases toward the pointer or an
//! input uses one: unlike an exponential approach it starts gently as well as
//! ending gently, and it keeps its speed when the goal changes.

/// Position and velocity.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spring {
    pub pos: f32,
    pub vel: f32,
}

/// Closer to the goal than this, and slower, counts as having arrived.
const REST: f32 = 1e-3;

impl Spring {
    pub fn at(pos: f32) -> Self {
        Spring { pos, vel: 0.0 }
    }

    /// Advances by `dt` seconds toward `goal`. `omega` is the natural
    /// frequency (rad/s): about 4 / omega seconds to arrive. `zeta` is the
    /// damping ratio: 1 arrives without overshoot, less than 1 rings.
    pub fn step(&mut self, goal: f32, omega: f32, zeta: f32, dt: f32) {
        let x = self.pos - goal;
        let v = self.vel;
        if zeta >= 1.0 {
            let c = v + omega * x;
            let decay = (-omega * dt).exp();
            self.pos = goal + (x + c * dt) * decay;
            self.vel = (v - omega * c * dt) * decay;
        } else {
            let damped = omega * (1.0 - zeta * zeta).sqrt();
            let c = (v + zeta * omega * x) / damped;
            let decay = (-zeta * omega * dt).exp();
            let (sin, cos) = (damped * dt).sin_cos();
            self.pos = goal + decay * (x * cos + c * sin);
            self.vel = decay * (v * cos - (omega * omega * x + zeta * omega * v) / damped * sin);
        }
    }

    /// Stops exactly at `goal` once there is nothing left to see, so that
    /// shaders which test for zero are not left running on a tiny remainder.
    pub fn settle(&mut self, goal: f32) {
        if (self.pos - goal).abs() < REST && self.vel.abs() < REST * 10.0 {
            *self = Spring::at(goal);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(mut s: Spring, zeta: f32, dt: f32, seconds: f32) -> Spring {
        for _ in 0..(seconds / dt).round() as u32 {
            s.step(1.0, 10.0, zeta, dt);
        }
        s
    }

    #[test]
    fn frame_rate_does_not_change_the_motion() {
        for zeta in [1.0, 0.6] {
            let fine = run(Spring::default(), zeta, 1.0 / 240.0, 0.5);
            let coarse = run(Spring::default(), zeta, 1.0 / 20.0, 0.5);
            assert!((fine.pos - coarse.pos).abs() < 1e-4, "{zeta}: {fine:?} {coarse:?}");
            assert!((fine.vel - coarse.vel).abs() < 1e-3, "{zeta}: {fine:?} {coarse:?}");
        }
    }

    #[test]
    fn starts_from_rest_and_arrives() {
        let first = run(Spring::default(), 1.0, 1.0 / 60.0, 1.0 / 60.0);
        assert!(first.pos < 0.02, "no jump at the start: {first:?}");
        let mut done = run(Spring::default(), 1.0, 1.0 / 60.0, 2.0);
        done.settle(1.0);
        assert_eq!(done, Spring::at(1.0));
    }

    #[test]
    fn only_an_underdamped_spring_overshoots() {
        let peak = |zeta| {
            let mut s = Spring::default();
            (0..120).fold(0.0f32, |peak, _| {
                s.step(1.0, 10.0, zeta, 1.0 / 60.0);
                peak.max(s.pos)
            })
        };
        assert!(peak(1.0) <= 1.0 + 1e-6);
        assert!(peak(0.6) > 1.05);
    }
}
