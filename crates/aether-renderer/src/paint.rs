//! The paint surface: alpha-blended rectangles, rounded fills and glyph runs.
//!
//! One canvas over an RGBA8 buffer. Everything the surface draws — the selection
//! pill, the caret, the divider, the text — goes through here, so the snapshot
//! image and the live window are the same pixels.

use crate::text::{TextFace, Typeface};
use aether_core::tokens::Rgba;

/// A rectangle in surface pixels.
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

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub fn inset(&self, by: f32) -> Rect {
        Rect::new(
            self.x + by,
            self.y + by,
            (self.w - by * 2.0).max(0.0),
            (self.h - by * 2.0).max(0.0),
        )
    }
}

/// RGBA8 canvas with a clip rectangle.
pub struct Canvas<'a> {
    pub width: u32,
    pub height: u32,
    pixels: &'a mut [u8],
    clip: Rect,
}

impl<'a> Canvas<'a> {
    pub fn new(width: u32, height: u32, pixels: &'a mut [u8]) -> Canvas<'a> {
        Canvas {
            width,
            height,
            pixels,
            clip: Rect::new(0.0, 0.0, width as f32, height as f32),
        }
    }

    pub fn clip(&self) -> Rect {
        self.clip
    }

    pub fn set_clip(&mut self, clip: Rect) {
        self.clip = clip;
    }

    /// Straight-alpha blend of one pixel; out-of-range and clipped pixels are dropped.
    pub fn blend(&mut self, x: i32, y: i32, color: Rgba, alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        if !self.clip.contains(fx, fy)
            || x < 0
            || y < 0
            || x >= self.width as i32
            || y >= self.height as i32
        {
            return;
        }
        let a = (alpha * color.a).clamp(0.0, 1.0);
        let index = ((y as u32 * self.width + x as u32) * 4) as usize;
        let dst = &mut self.pixels[index..index + 4];
        for (i, channel) in [color.r, color.g, color.b].iter().enumerate() {
            let src = (channel * 255.0).clamp(0.0, 255.0);
            dst[i] = (src * a + dst[i] as f32 * (1.0 - a)).round() as u8;
        }
        dst[3] = (dst[3] as f32 + 255.0 * a).min(255.0) as u8;
    }

    pub fn fill(&mut self, rect: Rect, color: Rgba, alpha: f32) {
        let x0 = rect.x.floor().max(self.clip.x).max(0.0) as i32;
        let y0 = rect.y.floor().max(self.clip.y).max(0.0) as i32;
        let x1 = rect
            .right()
            .ceil()
            .min(self.clip.right())
            .min(self.width as f32) as i32;
        let y1 = rect
            .bottom()
            .ceil()
            .min(self.clip.bottom())
            .min(self.height as f32) as i32;
        for y in y0..y1 {
            for x in x0..x1 {
                self.blend(x, y, color, alpha);
            }
        }
    }

    /// Filled rounded rectangle with a one-pixel antialiased edge.
    pub fn fill_rounded(&mut self, rect: Rect, radius: f32, color: Rgba, alpha: f32) {
        let radius = radius.min(rect.w * 0.5).min(rect.h * 0.5).max(0.0);
        let x0 = rect.x.floor().max(self.clip.x).max(0.0) as i32;
        let y0 = rect.y.floor().max(self.clip.y).max(0.0) as i32;
        let x1 = rect
            .right()
            .ceil()
            .min(self.clip.right())
            .min(self.width as f32) as i32;
        let y1 = rect
            .bottom()
            .ceil()
            .min(self.clip.bottom())
            .min(self.height as f32) as i32;
        let cx = rect.w * 0.5 - radius;
        let cy = rect.h * 0.5 - radius;
        for y in y0..y1 {
            for x in x0..x1 {
                let px = x as f32 + 0.5 - (rect.x + rect.w * 0.5);
                let py = y as f32 + 0.5 - (rect.y + rect.h * 0.5);
                let qx = px.abs() - cx;
                let qy = py.abs() - cy;
                let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
                let distance = outside + qx.max(qy).min(0.0) - radius;
                let coverage = (0.5 - distance).clamp(0.0, 1.0);
                if coverage > 0.0 {
                    self.blend(x, y, color, alpha * coverage);
                }
            }
        }
    }

    pub fn stroke_rounded(&mut self, rect: Rect, radius: f32, width: f32, color: Rgba, alpha: f32) {
        let radius = radius.min(rect.w * 0.5).min(rect.h * 0.5).max(0.0);
        let cx = rect.w * 0.5 - radius;
        let cy = rect.h * 0.5 - radius;
        let x0 = rect.x.floor().max(self.clip.x).max(0.0) as i32;
        let y0 = rect.y.floor().max(self.clip.y).max(0.0) as i32;
        let x1 = rect
            .right()
            .ceil()
            .min(self.clip.right())
            .min(self.width as f32) as i32;
        let y1 = rect
            .bottom()
            .ceil()
            .min(self.clip.bottom())
            .min(self.height as f32) as i32;
        for y in y0..y1 {
            for x in x0..x1 {
                let px = x as f32 + 0.5 - (rect.x + rect.w * 0.5);
                let py = y as f32 + 0.5 - (rect.y + rect.h * 0.5);
                let qx = px.abs() - cx;
                let qy = py.abs() - cy;
                let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
                let distance = outside + qx.max(qy).min(0.0) - radius;
                let coverage = ((width * 0.5) - distance.abs() + 0.5).clamp(0.0, 1.0);
                if coverage > 0.0 {
                    self.blend(x, y, color, alpha * coverage);
                }
            }
        }
    }

    /// Draws one run at `x`, baseline at `baseline_y`. Returns the advance width.
    pub fn text(
        &mut self,
        face: &TextFace,
        x: f32,
        baseline_y: f32,
        text: &str,
        color: Rgba,
        alpha: f32,
    ) -> f32 {
        let mut pen = x;
        for ch in text.chars() {
            let glyph = face.glyph(ch);
            if glyph.width > 0 && glyph.height > 0 {
                let origin_x = pen + glyph.xmin as f32;
                let origin_y = baseline_y - glyph.ymin as f32 - glyph.height as f32;
                for gy in 0..glyph.height {
                    for gx in 0..glyph.width {
                        let coverage = glyph.coverage_at(gx, gy) as f32 / 255.0;
                        if coverage > 0.0 {
                            self.blend(
                                origin_x as i32 + gx as i32,
                                origin_y as i32 + gy as i32,
                                color,
                                alpha * coverage,
                            );
                        }
                    }
                }
            }
            pen += glyph.advance;
        }
        pen - x
    }

    /// Draws a run centred inside `rect`.
    pub fn text_centered(
        &mut self,
        face: &TextFace,
        rect: Rect,
        baseline_y: f32,
        text: &str,
        color: Rgba,
        alpha: f32,
    ) {
        let width = face.width(text);
        let x = rect.x + (rect.w - width) * 0.5;
        self.text(face, x, baseline_y, text, color, alpha);
    }
}

/// The four sizes the surface uses, from the token scale.
pub struct Faces {
    pub query: TextFace,
    pub title: TextFace,
    pub body: TextFace,
    pub meta: TextFace,
}

impl Faces {
    /// Builds every size from one typeface, using the 6-step token scale.
    pub fn new(face: &Typeface, tokens: &aether_core::tokens::Tokens) -> Faces {
        Faces::scaled(face, tokens, 1.0)
    }

    /// Same scale, multiplied by a monitor's DPI factor.
    pub fn scaled(face: &Typeface, tokens: &aether_core::tokens::Tokens, scale: f32) -> Faces {
        let s = |px: f32| face.at(px * scale.max(0.5));
        Faces {
            query: s(tokens.type_scale[3]),
            title: s(tokens.type_scale[2]),
            body: s(tokens.type_scale[1]),
            meta: s(tokens.type_scale[0]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_writes_inside_the_bounds_only() {
        let mut px = vec![0u8; 4 * 4 * 4];
        let mut canvas = Canvas::new(4, 4, &mut px);
        canvas.fill(
            Rect::new(-5.0, -5.0, 100.0, 100.0),
            Rgba::rgb(255, 0, 0),
            1.0,
        );
        assert_eq!(&px[0..4], &[255, 0, 0, 255]);
        assert_eq!(px.len(), 64);
    }

    #[test]
    fn clip_keeps_paint_out_of_the_margin() {
        let mut px = vec![0u8; 8 * 8 * 4];
        let mut canvas = Canvas::new(8, 8, &mut px);
        canvas.set_clip(Rect::new(2.0, 2.0, 2.0, 2.0));
        canvas.fill(Rect::new(0.0, 0.0, 8.0, 8.0), Rgba::rgb(0, 255, 0), 1.0);
        let count = px.chunks(4).filter(|p| p[1] > 0).count();
        assert_eq!(count, 4, "only the 2x2 clip window is painted");
    }

    #[test]
    fn rounded_fill_antialiases_its_corners() {
        let mut px = vec![0u8; 20 * 20 * 4];
        let mut canvas = Canvas::new(20, 20, &mut px);
        canvas.fill_rounded(
            Rect::new(2.0, 2.0, 16.0, 16.0),
            8.0,
            Rgba::rgb(255, 255, 255),
            1.0,
        );
        let inside = px.chunks(4).nth(10 * 20 + 10).unwrap()[0];
        let corner = px.chunks(4).nth(3 * 20 + 3).unwrap()[0];
        assert_eq!(inside, 255);
        assert!(corner < 200, "the corner should be faded, got {corner}");
    }

    #[test]
    fn alpha_blending_is_straight() {
        let mut px = vec![0u8; 4];
        let mut canvas = Canvas::new(1, 1, &mut px);
        canvas.fill(Rect::new(0.0, 0.0, 1.0, 1.0), Rgba::rgb(255, 255, 255), 0.5);
        assert!((px[0] as i32 - 128).abs() <= 1);
    }

    #[test]
    fn rect_helpers_agree() {
        let r = Rect::new(10.0, 20.0, 30.0, 40.0);
        assert_eq!((r.right(), r.bottom()), (40.0, 60.0));
        assert!(r.contains(10.0, 20.0));
        assert!(!r.contains(40.0, 20.0));
        assert_eq!(r.inset(5.0), Rect::new(15.0, 25.0, 20.0, 30.0));
    }
}
