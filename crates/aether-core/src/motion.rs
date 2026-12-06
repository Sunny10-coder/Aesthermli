//! Motion primitives shared by every surface: one spring, one integrator.
//!
//! The launcher, dock, notch and widgets all animate with this type, so
//! everything settles at the same rate and reduced-motion can be applied once.

/// A critically damped spring driving one scalar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
}

impl Spring {
    pub fn new(value: f32) -> Spring {
        Spring {
            value,
            velocity: 0.0,
            target: value,
        }
    }

    /// One integration step; `stiffness` and `damping` are per-second units.
    /// `dt` is clamped so a stalled frame cannot explode the simulation.
    pub fn step(&mut self, dt: f32, stiffness: f32, damping: f32) {
        let dt = dt.clamp(0.0, 0.1);
        let force = -stiffness * (self.value - self.target) - damping * self.velocity;
        self.velocity += force * dt;
        self.value += self.velocity * dt;
    }

    /// True once the spring is at rest within a thousandth of a pixel.
    pub fn settled(&self) -> bool {
        (self.value - self.target).abs() < 0.001 && self.velocity.abs() < 0.001
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_settles_at_target() {
        let mut s = Spring::new(0.0);
        s.target = 1.0;
        for _ in 0..400 {
            s.step(1.0 / 60.0, 170.0, 26.0);
        }
        assert!(s.settled());
        assert!((s.value - 1.0).abs() < 0.01);
    }

    #[test]
    fn huge_dt_is_clamped() {
        let mut s = Spring::new(0.0);
        s.target = 100.0;
        // A stalled frame must not explode the integrator: dt is clamped, so the
        // step stays a normal frame's worth and a small overshoot is fine.
        s.step(5.0, 170.0, 26.0);
        assert!(s.value.is_finite() && s.velocity.is_finite());
        assert!(s.value.abs() < 200.0, "step stayed bounded: {}", s.value);
    }

    #[test]
    fn reduced_motion_jumps_to_target() {
        let mut s = Spring::new(0.0);
        s.target = 1.0;
        // A caller that wants no animation sets value = target directly.
        s.value = s.target;
        s.velocity = 0.0;
        assert!(s.settled());
    }
}
