//! Optical model shared by the GPU shader and the CPU reference rasterizer.
//!
//! The panel behaves like a thin rounded lens: the signed distance to its edge
//! drives a height field, the height field drives a normal, the normal bends the
//! backdrop, and the Fresnel term lights the rim. Keeping this arithmetic in one
//! place is what makes the preview honest.

use aether_core::Rgba;
use std::ops::{Add, Mul, Sub};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Vec2 = Vec2 { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Vec2 {
        Vec2 { x, y }
    }

    pub fn length(self) -> f32 {
        (self.x * self.x + self.y * self.y).sqrt()
    }

    pub fn normalized(self) -> Vec2 {
        let len = self.length();
        if len <= f32::EPSILON {
            Vec2::default()
        } else {
            Vec2::new(self.x / len, self.y / len)
        }
    }

    pub fn dot(self, other: Vec2) -> f32 {
        self.x * other.x + self.y * other.y
    }
}

impl Add for Vec2 {
    type Output = Vec2;
    fn add(self, rhs: Vec2) -> Vec2 {
        Vec2::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl Sub for Vec2 {
    type Output = Vec2;
    fn sub(self, rhs: Vec2) -> Vec2 {
        Vec2::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl Mul<f32> for Vec2 {
    type Output = Vec2;
    fn mul(self, rhs: f32) -> Vec2 {
        Vec2::new(self.x * rhs, self.y * rhs)
    }
}

/// A rectangle in physical pixels, top-left origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn center(&self) -> Vec2 {
        Vec2::new(self.x + self.w * 0.5, self.y + self.h * 0.5)
    }

    pub fn half(&self) -> Vec2 {
        Vec2::new(self.w * 0.5, self.h * 0.5)
    }

    pub fn contains(&self, p: Vec2) -> bool {
        p.x >= self.x && p.y >= self.y && p.x <= self.x + self.w && p.y <= self.y + self.h
    }
}

/// Signed distance to a rounded rectangle; negative inside.
pub fn rounded_box_sdf(p: Vec2, half: Vec2, radius: f32) -> f32 {
    let r = radius.min(half.x).min(half.y).max(0.0);
    let q = Vec2::new(p.x.abs() - half.x + r, p.y.abs() - half.y + r);
    let outside = Vec2::new(q.x.max(0.0), q.y.max(0.0)).length();
    outside + q.x.max(q.y).min(0.0) - r
}

pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < f32::EPSILON {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Schlick-style Fresnel, normalised to 0..1.
pub fn fresnel(cos_theta: f32, power: f32) -> f32 {
    let c = cos_theta.clamp(0.0, 1.0);
    (1.0 - c).powf(power.max(0.0))
}

/// 1 at the lens edge, falling to 0 towards the centre.
pub fn edge_bend(depth: f32, radius: f32) -> f32 {
    let r = radius.max(1.0);
    let t = (depth / (r * 1.6)).clamp(0.0, 1.0);
    (1.0 - t).powi(3)
}

/// Outward direction of the lens normal at a point inside the panel.
pub fn lens_normal(p: Vec2, half: Vec2) -> Vec2 {
    let squashed = Vec2::new(p.x / half.x.max(1.0), p.y / half.y.max(1.0));
    squashed.normalized()
}

/// Deterministic hash noise in 0..1 for film grain.
pub fn hash_noise(x: u32, y: u32, seed: u32) -> f32 {
    let mut h =
        x.wrapping_mul(0x9E37_79B9) ^ y.wrapping_mul(0x85EB_CA6B) ^ seed.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846C_A68B);
    h ^= h >> 16;
    (h & 0x00FF_FFFF) as f32 / 16_777_215.0
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

pub fn lerp_rgba(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    Rgba {
        r: lerp(a.r, b.r, t),
        g: lerp(a.g, b.g, t),
        b: lerp(a.b, b.b, t),
        a: lerp(a.a, b.a, t),
    }
}

/// Adjusts saturation around the pixel's own luminance.
pub fn saturate(c: Rgba, amount: f32) -> Rgba {
    let lum = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    Rgba {
        r: (lum + (c.r - lum) * amount).clamp(0.0, 1.0),
        g: (lum + (c.g - lum) * amount).clamp(0.0, 1.0),
        b: (lum + (c.b - lum) * amount).clamp(0.0, 1.0),
        a: c.a,
    }
}

/// Source-over compositing with straight alpha.
pub fn over(src: Rgba, dst: Rgba) -> Rgba {
    let a = src.a + dst.a * (1.0 - src.a);
    if a <= f32::EPSILON {
        return Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };
    }
    Rgba {
        r: (src.r * src.a + dst.r * dst.a * (1.0 - src.a)) / a,
        g: (src.g * src.a + dst.g * dst.a * (1.0 - src.a)) / a,
        b: (src.b * src.a + dst.b * dst.a * (1.0 - src.a)) / a,
        a,
    }
}

/// Contrast-aware tint: on bright backdrops the glass darkens slightly instead
/// of washing out; on dark ones it lifts. Keeps 4.5:1 text contrast possible.
pub fn adaptive_tint(tint: Rgba, backdrop_luminance: f32, enabled: bool) -> Rgba {
    if !enabled {
        return tint;
    }
    let adjustment = (backdrop_luminance - 0.35) * 0.55;
    Rgba {
        r: (tint.r - adjustment).clamp(0.0, 1.0),
        g: (tint.g - adjustment).clamp(0.0, 1.0),
        b: (tint.b - adjustment).clamp(0.0, 1.0),
        a: tint.a,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdf_is_negative_inside_and_positive_outside() {
        let half = Vec2::new(100.0, 50.0);
        assert!(rounded_box_sdf(Vec2::ZERO, half, 22.0) < -30.0);
        assert!(rounded_box_sdf(Vec2::new(200.0, 0.0), half, 22.0) > 0.0);
        // Corner is outside even though |x| and |y| are within the half extents.
        assert!(rounded_box_sdf(Vec2::new(99.0, 49.0), half, 22.0) > 0.0);
        // On the straight edge the distance is zero.
        assert!(rounded_box_sdf(Vec2::new(100.0, 0.0), half, 22.0).abs() < 0.01);
    }

    #[test]
    fn edge_bend_peaks_at_the_rim() {
        assert!(edge_bend(0.0, 22.0) > edge_bend(10.0, 22.0));
        assert!(edge_bend(80.0, 22.0) < 0.01);
    }

    #[test]
    fn fresnel_lights_grazing_angles() {
        assert!((fresnel(1.0, 3.0)).abs() < 1e-6);
        assert!(fresnel(0.0, 3.0) > 0.99);
        assert!(fresnel(0.5, 1.0) > fresnel(0.5, 5.0));
    }

    #[test]
    fn over_and_lerp_stay_in_gamut() {
        let a = Rgba::rgba(0xFF, 0, 0, 0.5);
        let b = Rgba::rgba(0, 0, 0xFF, 0.5);
        let c = over(a, b);
        assert!(c.r <= 1.0 && c.b <= 1.0 && c.a <= 1.0);
        let d = lerp_rgba(a, b, 0.5);
        assert!((d.r - 0.5).abs() < 0.01);
    }

    #[test]
    fn grain_is_deterministic_and_bounded() {
        let a = hash_noise(10, 20, 7);
        assert_eq!(a, hash_noise(10, 20, 7));
        assert!((0.0..=1.0).contains(&a));
        assert_ne!(a, hash_noise(11, 20, 7));
    }

    #[test]
    fn adaptive_tint_darkens_over_bright_backdrops() {
        let tint = Rgba::rgba(0xFF, 0xFF, 0xFF, 0.1);
        let bright = adaptive_tint(tint, 0.9, true);
        let dark = adaptive_tint(tint, 0.05, true);
        assert!(bright.r < dark.r);
        assert_eq!(adaptive_tint(tint, 0.9, false), tint);
    }
}
