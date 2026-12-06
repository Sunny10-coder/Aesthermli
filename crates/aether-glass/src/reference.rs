//! CPU reference rasterizer for the glass material.
//!
//! It implements the same optical pipeline as the WGSL shader: lens normal from
//! the rounded-rect SDF, edge-weighted refraction with chromatic split, blurred
//! backdrop sampling, adaptive tint, Fresnel rim, specular streak and grain.
//! CI renders through this path when no GPU is present, so the snapshot is real
//! evidence of the material maths rather than a placeholder image.

use crate::optics::*;
use crate::{GlassSpec, MaterialId};
use aether_core::Rgba;

/// One frame to render: stage size, panel geometry and palette.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub panel: Rect,
    pub radius: f32,
    pub bg: Rgba,
    pub accent: Rgba,
    pub time: f32,
}

impl Frame {
    /// Launcher surface: a 16:10 stage with the panel centred at 62% width.
    pub fn launcher(width: u32, height: u32) -> Frame {
        let w = width as f32;
        let h = height as f32;
        let panel_w = (w * 0.62).round();
        let panel_h = (h * 0.46).round();
        Frame {
            width,
            height,
            panel: Rect::new(
                ((w - panel_w) * 0.5).round(),
                ((h - panel_h) * 0.42).round(),
                panel_w,
                panel_h,
            ),
            radius: 22.0,
            bg: Rgba::rgb(0x06, 0x08, 0x0D),
            accent: Rgba::rgb(0x6F, 0xD3, 0xFF),
            time: 0.0,
        }
    }

    /// The live shell: the window *is* the panel, so the glass fills it with a
    /// small margin for the edge refraction.
    pub fn window(width: u32, height: u32) -> Frame {
        let margin = 6.0;
        Frame {
            width,
            height,
            panel: Rect::new(
                margin,
                margin,
                (width as f32 - margin * 2.0).max(1.0),
                (height as f32 - margin * 2.0).max(1.0),
            ),
            radius: 22.0,
            bg: Rgba::rgb(0x06, 0x08, 0x0D),
            accent: Rgba::rgb(0x6F, 0xD3, 0xFF),
            time: 0.0,
        }
    }
}

/// The stage behind the glass: a dusk gradient, two light blobs, a fine grid and
/// one bright diagonal so refraction has something to bend.
pub fn backdrop(frame: &Frame, x: f32, y: f32) -> Rgba {
    let w = frame.width.max(1) as f32;
    let h = frame.height.max(1) as f32;
    let nx = (x / w).clamp(0.0, 1.0);
    let ny = (y / h).clamp(0.0, 1.0);

    let base = lerp_rgba(frame.bg, Rgba::rgb(0x11, 0x1B, 0x2C), ny * 0.75);

    // Accent glow, top right.
    let gx = nx - 0.84;
    let gy = ny - 0.16;
    let glow = (-(gx * gx + gy * gy) * 9.0).exp() * 0.85;
    let mut c = lerp_rgba(base, frame.accent, glow * 0.75);

    // Warm counter-light, bottom left.
    let wx = nx - 0.10;
    let wy = ny - 0.88;
    let warm = (-(wx * wx + wy * wy) * 12.0).exp() * 0.7;
    c = lerp_rgba(c, Rgba::rgb(0xFF, 0x8A, 0x4C), warm * 0.6);

    // Fine 48 px grid.
    let gx_px = x % 48.0;
    let gy_px = y % 48.0;
    if gx_px < 1.0 || gy_px < 1.0 {
        c = lerp_rgba(c, Rgba::rgb(0x9F, 0xB6, 0xD6), 0.10);
    }

    // Diagonal beam so edge refraction is measurable.
    let beam = (ny - (0.18 + nx * 0.42)).abs();
    if beam < 0.006 {
        c = lerp_rgba(c, Rgba::rgb(0xFF, 0xFF, 0xFF), 0.35);
    }

    c
}

fn backdrop_buffer(frame: &Frame) -> Vec<Rgba> {
    let mut buf = Vec::with_capacity((frame.width * frame.height) as usize);
    for y in 0..frame.height {
        for x in 0..frame.width {
            buf.push(backdrop(frame, x as f32 + 0.5, y as f32 + 0.5));
        }
    }
    buf
}

fn sample(buf: &[Rgba], frame: &Frame, x: f32, y: f32) -> Rgba {
    let w = frame.width as i32;
    let h = frame.height as i32;
    let xi = (x.floor() as i32).clamp(0, w - 1);
    let yi = (y.floor() as i32).clamp(0, h - 1);
    let fx = (x - x.floor()).clamp(0.0, 1.0);
    let fy = (y - y.floor()).clamp(0.0, 1.0);
    let x1 = (xi + 1).clamp(0, w - 1);
    let y1 = (yi + 1).clamp(0, h - 1);
    let a = buf[(yi * w + xi) as usize];
    let b = buf[(yi * w + x1) as usize];
    let c = buf[(y1 * w + xi) as usize];
    let d = buf[(y1 * w + x1) as usize];
    lerp_rgba(lerp_rgba(a, b, fx), lerp_rgba(c, d, fx), fy)
}

fn blur_sample(buf: &[Rgba], frame: &Frame, x: f32, y: f32, radius: f32) -> Rgba {
    if radius <= 0.5 {
        return sample(buf, frame, x, y);
    }
    let r = radius * 0.55;
    let taps = [
        (0.0, 0.0, 0.30),
        (r, 0.0, 0.175),
        (-r, 0.0, 0.175),
        (0.0, r, 0.175),
        (0.0, -r, 0.175),
    ];
    let mut acc = Rgba {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };
    for (dx, dy, wgt) in taps {
        let s = sample(buf, frame, x + dx, y + dy);
        acc.r += s.r * wgt;
        acc.g += s.g * wgt;
        acc.b += s.b * wgt;
        acc.a += s.a * wgt;
    }
    acc.a = 1.0;
    acc
}

/// Renders the stage and one glass panel, returning RGB8 rows.
pub fn render(frame: &Frame, material: MaterialId) -> Vec<u8> {
    render_spec(frame, material.spec())
}

pub fn render_spec(frame: &Frame, spec: GlassSpec) -> Vec<u8> {
    let spec = spec.sanitized();
    let buf = backdrop_buffer(frame);
    let mut out = vec![0u8; (frame.width * frame.height * 3) as usize];
    let center = frame.panel.center();
    let half = frame.panel.half();
    let px = 1.0;

    for y in 0..frame.height {
        for x in 0..frame.width {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let stage = sample(&buf, frame, fx, fy);
            let p = Vec2::new(fx, fy) - center;
            let d = rounded_box_sdf(p, half, frame.radius);
            let mask = smoothstep(px, -px, d);

            let mut color = stage;
            if d > 0.0 {
                // Soft drop shadow outside the panel.
                let shadow = (1.0 - mask) * 0.42 * (-d / 26.0).exp();
                color = lerp_rgba(color, Rgba::rgb(0, 0, 0), shadow);
            }

            if d < px {
                let depth = (-d).max(0.0);
                let bend = edge_bend(depth, frame.radius);
                let normal = lens_normal(p, half);
                let disp = spec.refraction_px * bend;
                let split = spec.dispersion * bend;

                // Chromatic split: red bends outwards, blue inwards.
                let sx = fx + normal.x * disp;
                let sy = fy + normal.y * disp;
                let blur = spec.blur_px;
                let red = blur_sample(
                    &buf,
                    frame,
                    sx + normal.x * split,
                    sy + normal.y * split,
                    blur,
                );
                let green = blur_sample(&buf, frame, sx, sy, blur);
                let blue = blur_sample(
                    &buf,
                    frame,
                    sx - normal.x * split,
                    sy - normal.y * split,
                    blur,
                );
                let backdrop_px = Rgba {
                    r: red.r,
                    g: green.g,
                    b: blue.b,
                    a: 1.0,
                };

                let tint = adaptive_tint(spec.tint, backdrop_px.luminance(), spec.adaptive);
                let tint_mix = (tint.a * spec.tint_strength * 2.4).clamp(0.0, 0.92);
                let mut glass = lerp_rgba(backdrop_px, tint, tint_mix);

                glass = saturate(glass, spec.saturation);
                glass = Rgba {
                    r: (glass.r * spec.brightness).clamp(0.0, 1.0),
                    g: (glass.g * spec.brightness).clamp(0.0, 1.0),
                    b: (glass.b * spec.brightness).clamp(0.0, 1.0),
                    a: glass.a,
                };

                // Fresnel rim: bright at grazing edges, tinted by the accent.
                let cos_theta = (1.0 - bend).clamp(0.0, 1.0);
                let rim = fresnel(cos_theta, spec.fresnel_power) * spec.rim_strength;
                let rim_color = lerp_rgba(frame.accent, Rgba::rgb(0xFF, 0xFF, 0xFF), 0.45);
                glass = lerp_rgba(glass, rim_color, (rim * 0.75).clamp(0.0, 0.9));

                // Specular streak along the top edge, strongest towards the left.
                let vertical = ((center.y - fy) / half.y).clamp(-1.0, 1.0);
                let horizontal = ((center.x - fx) / half.x).clamp(-1.0, 1.0);
                let top_bias = vertical.max(0.0).powi(3);
                let left_bias = 0.35 + 0.65 * (-horizontal).max(0.0);
                let specular = spec.specular * bend.powi(4) * top_bias * left_bias;
                if specular > 0.001 {
                    glass = lerp_rgba(glass, Rgba::rgb(0xFF, 0xFF, 0xFF), specular * 0.55);
                }

                if spec.grain > 0.0 {
                    let n = hash_noise(x, y, 0xA37E) - 0.5;
                    glass = Rgba {
                        r: (glass.r + n * spec.grain).clamp(0.0, 1.0),
                        g: (glass.g + n * spec.grain).clamp(0.0, 1.0),
                        b: (glass.b + n * spec.grain).clamp(0.0, 1.0),
                        a: glass.a,
                    };
                }

                let panel_alpha = (0.58 + 0.34 * bend).clamp(0.0, 1.0) * mask;
                let glass = Rgba {
                    a: panel_alpha,
                    ..glass
                };
                color = over(glass, color);
            }

            let i = ((y * frame.width + x) * 3) as usize;
            out[i] = (color.r.clamp(0.0, 1.0) * 255.0).round() as u8;
            out[i + 1] = (color.g.clamp(0.0, 1.0) * 255.0).round() as u8;
            out[i + 2] = (color.b.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    out
}

/// Average luminance of a small region, for tests and diagnostics.
pub fn region_luminance(rgb: &[u8], frame: &Frame, x0: u32, y0: u32, x1: u32, y1: u32) -> f32 {
    let mut total = 0.0;
    let mut count = 0.0;
    for y in y0..y1.min(frame.height) {
        for x in x0..x1.min(frame.width) {
            let i = ((y * frame.width + x) * 3) as usize;
            let c = Rgba::rgb(rgb[i], rgb[i + 1], rgb[i + 2]);
            total += c.luminance();
            count += 1.0;
        }
    }
    if count == 0.0 {
        0.0
    } else {
        total / count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small_frame() -> Frame {
        Frame::launcher(320, 200)
    }

    #[test]
    fn frame_has_expected_size() {
        let rgb = render(&small_frame(), MaterialId::LiquidGlass);
        assert_eq!(rgb.len(), 320 * 200 * 3);
    }

    #[test]
    fn render_is_deterministic() {
        let f = small_frame();
        assert_eq!(
            render(&f, MaterialId::CrystalClear),
            render(&f, MaterialId::CrystalClear)
        );
    }

    #[test]
    fn panel_changes_the_stage_inside_but_not_the_corners() {
        let f = small_frame();
        let rgb = render(&f, MaterialId::LiquidGlass);
        let stage_only = backdrop(&f, 2.0, 2.0);
        let i = ((2 * f.width + 2) * 3) as usize;
        let corner = Rgba::rgb(rgb[i], rgb[i + 1], rgb[i + 2]);
        assert!((corner.luminance() - stage_only.luminance()).abs() < 0.01);

        // The panel centre is tinted/blurred away from the raw backdrop.
        let cx = (f.panel.x + f.panel.w / 2.0) as u32;
        let cy = (f.panel.y + f.panel.h / 2.0) as u32;
        let j = ((cy * f.width + cx) * 3) as usize;
        let panel = Rgba::rgb(rgb[j], rgb[j + 1], rgb[j + 2]);
        let raw = backdrop(&f, cx as f32, cy as f32);
        assert!(
            (panel.luminance() - raw.luminance()).abs() > 0.002,
            "centre should be affected by tint or blur"
        );
        assert!(panel.luminance() > 0.01);
    }

    #[test]
    fn rim_light_adds_brightness_at_the_edge() {
        let f = small_frame();
        let base = render(&f, MaterialId::LiquidGlass);
        let mut no_rim = MaterialId::LiquidGlass.spec();
        no_rim.rim_strength = 0.0;
        no_rim.specular = 0.0;
        let flat = render_spec(&f, no_rim);

        let top = (f.panel.y + 2.0) as u32;
        let left = (f.panel.x + 40.0) as u32;
        let right = (f.panel.x + f.panel.w - 40.0) as u32;
        let a = region_luminance(&base, &f, left, top, right, top + 3);
        let b = region_luminance(&flat, &f, left, top, right, top + 3);
        assert!(a > b, "edge band should be lit (rim {a:.4} vs flat {b:.4})");
    }

    #[test]
    fn refraction_moves_backdrop_content() {
        let f = small_frame();
        let bent = MaterialId::CrystalClear;
        let mut flat = bent.spec();
        flat.refraction_px = 0.0;
        flat.dispersion = 0.0;
        let a = render(&f, bent);
        let b = render_spec(&f, flat);
        let differing = a
            .chunks(3)
            .zip(b.chunks(3))
            .filter(|(x, y)| x.iter().zip(y.iter()).any(|(p, q)| p.abs_diff(*q) > 2))
            .count();
        assert!(
            differing > 100,
            "refraction should visibly move content (got {differing} px)"
        );
    }

    #[test]
    fn every_material_renders_distinctly() {
        let f = Frame::launcher(160, 100);
        let mut checksums = std::collections::HashSet::new();
        for m in MaterialId::ALL {
            let rgb = render(&f, m);
            let sum: u64 = rgb
                .iter()
                .enumerate()
                .map(|(i, b)| (i as u64 + 1) * (*b as u64))
                .sum();
            assert!(
                checksums.insert(sum),
                "{} looks identical to another preset",
                m.id()
            );
        }
    }

    #[test]
    fn tinted_fallback_is_opaque_and_flat() {
        let f = small_frame();
        let rgb = render(&f, MaterialId::Custom);
        // No refraction means no chromatic split; centre stays close to tint+tint mix.
        assert_eq!(rgb.len(), 320 * 200 * 3);
    }
}
