//! Glyph rasterisation and the native text layout measurement.
//!
//! One open-source face is loaded from the system (or from `AETHER_FONT`) and
//! rasterised at the sizes the surface asks for. [`TextFace`] implements
//! [`aether_ui::layout::Measure`], so line breaking and caret placement use the
//! exact advances the renderer will draw — no estimate, no second font.

use aether_ui::layout::Measure;
use fontdue::{Font, FontSettings};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// A rasterised glyph and where it sits relative to the pen.
#[derive(Debug, Clone)]
pub struct Glyph {
    pub width: usize,
    pub height: usize,
    /// Left bearing from the pen, in pixels.
    pub xmin: i32,
    /// Distance from the baseline up to the top of the bitmap.
    pub ymin: i32,
    pub advance: f32,
    /// 8-bit coverage, `width * height` samples in row order.
    pub coverage: Vec<u8>,
}

impl Glyph {
    pub fn coverage_at(&self, x: usize, y: usize) -> u8 {
        if x < self.width && y < self.height {
            self.coverage[y * self.width + x]
        } else {
            0
        }
    }
}

/// The loaded typeface, shared by every size on the surface.
#[derive(Clone)]
pub struct Typeface {
    font: Arc<Font>,
    name: String,
}

impl std::fmt::Debug for Typeface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Typeface")
            .field("name", &self.name)
            .finish()
    }
}

impl Typeface {
    /// Loads a font file from disk.
    pub fn from_file(path: impl AsRef<Path>) -> Option<Typeface> {
        let bytes = std::fs::read(path.as_ref()).ok()?;
        let font = Font::from_bytes(bytes, FontSettings::default()).ok()?;
        Some(Typeface {
            font: Arc::new(font),
            name: path.as_ref().display().to_string(),
        })
    }

    /// Loads from memory (tests, embedded faces).
    pub fn from_bytes(bytes: Vec<u8>, name: &str) -> Option<Typeface> {
        let font = Font::from_bytes(bytes, FontSettings::default()).ok()?;
        Some(Typeface {
            font: Arc::new(font),
            name: name.to_string(),
        })
    }

    /// Finds a face on this machine: `AETHER_FONT` first, then the platform's
    /// UI face, then whatever well-known sans-serif exists.
    pub fn system() -> Option<Typeface> {
        let mut candidates: Vec<String> = Vec::new();
        if let Ok(path) = std::env::var("AETHER_FONT") {
            candidates.push(path);
        }
        candidates.extend(
            [
                r"C:\Windows\Fonts\segoeui.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
                "/System/Library/Fonts/Helvetica.ttc",
            ]
            .into_iter()
            .map(String::from),
        );
        for path in &candidates {
            if let Some(face) = Typeface::from_file(path) {
                return Some(face);
            }
        }
        None
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// A face at one pixel size with its own glyph cache.
    pub fn at(&self, px: f32) -> TextFace {
        TextFace {
            font: Arc::clone(&self.font),
            px,
            cache: RefCell::new(HashMap::new()),
        }
    }

    fn ascender_ratio(&self) -> f32 {
        let m = self.font.horizontal_line_metrics(100.0);
        match m {
            Some(m) if m.ascent > 0.0 && m.ascent - m.descent > 0.0 => {
                m.ascent / (m.ascent - m.descent)
            }
            _ => 0.79,
        }
    }

    /// Distance from the top of a line box to the baseline, as a ratio of `px`.
    pub fn baseline_ratio(&self) -> f32 {
        self.ascender_ratio().clamp(0.6, 0.95)
    }

    pub fn line_height_ratio(&self) -> f32 {
        self.font
            .horizontal_line_metrics(100.0)
            .map(|m| (m.ascent - m.descent + m.line_gap) / 100.0)
            .unwrap_or(1.35)
            .clamp(1.0, 1.6)
    }
}

/// One size of the typeface with a glyph cache.
pub struct TextFace {
    font: Arc<Font>,
    px: f32,
    cache: RefCell<HashMap<u32, Arc<Glyph>>>,
}

impl std::fmt::Debug for TextFace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextFace").field("px", &self.px).finish()
    }
}

impl TextFace {
    pub fn px(&self) -> f32 {
        self.px
    }

    /// Baseline offset inside a line box of this size.
    pub fn baseline(&self) -> f32 {
        self.px
            * self
                .font
                .horizontal_line_metrics(self.px)
                .map(|m| m.ascent / self.px)
                .unwrap_or(0.79)
    }

    /// Rasterises a character once and caches the coverage bitmap.
    pub fn glyph(&self, ch: char) -> Arc<Glyph> {
        if let Some(g) = self.cache.borrow().get(&(ch as u32)) {
            return Arc::clone(g);
        }
        let (metrics, coverage) = self.font.rasterize(ch, self.px);
        let glyph = Arc::new(Glyph {
            width: metrics.width,
            height: metrics.height,
            xmin: metrics.xmin,
            ymin: metrics.ymin,
            advance: metrics.advance_width,
            coverage,
        });
        self.cache
            .borrow_mut()
            .insert(ch as u32, Arc::clone(&glyph));
        glyph
    }

    /// Width of a run with kerning ignored (matching the layout pass).
    pub fn width(&self, text: &str) -> f32 {
        text.chars().map(|c| self.glyph(c).advance).sum()
    }

    /// Longest prefix of `text` that fits in `max_width`, without an ellipsis.
    pub fn fit(&self, text: &str, max_width: f32) -> (String, f32) {
        let mut out = String::new();
        let mut width = 0.0;
        for ch in text.chars() {
            let advance = self.glyph(ch).advance;
            if width + advance > max_width {
                break;
            }
            out.push(ch);
            width += advance;
        }
        (out, width)
    }
}

impl Measure for TextFace {
    fn advance(&self, ch: char, px: f32) -> f32 {
        if (px - self.px).abs() < 0.01 {
            self.glyph(ch).advance
        } else {
            self.font.metrics(ch, px).advance_width
        }
    }

    fn line_height(&self, px: f32) -> f32 {
        px * self
            .font
            .horizontal_line_metrics(px)
            .map(|m| (m.ascent - m.descent + m.line_gap) / px)
            .unwrap_or(1.35)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face() -> Option<(Typeface, TextFace)> {
        // CI has DejaVu; a bare machine may not, so the font-dependent tests skip.
        let t = Typeface::system()?;
        let f = t.at(16.0);
        Some((t, f))
    }

    #[test]
    fn glyphs_rasterise_with_ink() {
        let Some((_t, f)) = face() else {
            return;
        };
        let glyph = f.glyph('A');
        assert!(glyph.width > 0 && glyph.height > 0);
        assert!(
            glyph.coverage.iter().any(|&c| c > 128),
            "A should have solid ink"
        );
        assert!(glyph.advance > 0.0);
    }

    #[test]
    fn space_has_no_ink_but_has_an_advance() {
        let Some((_t, f)) = face() else {
            return;
        };
        let glyph = f.glyph(' ');
        assert!(glyph.advance > 0.0);
        assert!(glyph.coverage.iter().all(|&c| c == 0));
    }

    #[test]
    fn advance_grows_with_size() {
        let Some((t, _f)) = face() else {
            return;
        };
        let small = t.at(12.0);
        let large = t.at(24.0);
        assert!(large.width("Aether") > small.width("Aether"));
    }

    #[test]
    fn fit_stops_at_the_limit() {
        let Some((_t, f)) = face() else {
            return;
        };
        let (text, width) = f.fit("quarterly report", 60.0);
        assert!(width <= 60.0);
        assert!(text.len() < "quarterly report".len());
    }

    #[test]
    fn line_height_is_between_one_and_two_ems() {
        let Some((_t, f)) = face() else {
            return;
        };
        let h = f.line_height(16.0);
        assert!((16.0..=32.0).contains(&h), "line height {h}");
    }
}
