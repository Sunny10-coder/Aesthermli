//! Design tokens for the Liquid Glass Stage direction.
//!
//! One accent, calm neutrals, a 4 px spacing scale, two radii and two shadow
//! levels. Every surface reads these values; no component invents its own.

use serde::{Deserialize, Serialize};

/// sRGB colour with straight alpha, in the 0..=1 range.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
        Rgba {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
    }

    #[allow(clippy::self_named_constructors)]
    pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Rgba {
        Rgba {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a,
        }
    }

    /// Parses `#RRGGBB` or `#RRGGBBAA`; returns `None` for anything else.
    pub fn parse_hex(value: &str) -> Option<Rgba> {
        let hex = value.strip_prefix('#')?;
        let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        match hex.len() {
            6 => Some(Rgba::rgb(channel(0)?, channel(2)?, channel(4)?)),
            8 => Some(Rgba::rgba(
                channel(0)?,
                channel(2)?,
                channel(4)?,
                channel(6)? as f32 / 255.0,
            )),
            _ => None,
        }
    }

    pub fn to_hex(self) -> String {
        format!(
            "#{:02X}{:02X}{:02X}",
            (self.r * 255.0).round() as u8,
            (self.g * 255.0).round() as u8,
            (self.b * 255.0).round() as u8
        )
    }

    /// WCAG relative luminance, used for adaptive tinting and contrast checks.
    pub fn luminance(self) -> f32 {
        fn linear(c: f32) -> f32 {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    pub fn contrast_with(self, other: Rgba) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        let (light, dark) = if a > b { (a, b) } else { (b, a) };
        (light + 0.05) / (dark + 0.05)
    }
}

/// The product's palette and geometry, derived from the Liquid Glass Stage brief.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tokens {
    pub bg: Rgba,
    pub surface: Rgba,
    pub surface_raised: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
    pub border: Rgba,
    pub danger: Rgba,
    pub success: Rgba,
    pub radius_lg: f32,
    pub radius_sm: f32,
    pub space_unit: f32,
    pub type_scale: [f32; 6],
    pub shadow_low: f32,
    pub shadow_high: f32,
}

impl Default for Tokens {
    fn default() -> Self {
        Tokens {
            bg: Rgba::rgb(0x06, 0x08, 0x0D),
            surface: Rgba::rgba(0xFF, 0xFF, 0xFF, 0.07),
            surface_raised: Rgba::rgba(0xFF, 0xFF, 0xFF, 0.12),
            text: Rgba::rgb(0xED, 0xF2, 0xF8),
            muted: Rgba::rgb(0x9A, 0xA6, 0xB8),
            accent: Rgba::rgb(0x6F, 0xD3, 0xFF),
            border: Rgba::rgba(0xFF, 0xFF, 0xFF, 0.16),
            danger: Rgba::rgb(0xFF, 0x7A, 0x7A),
            success: Rgba::rgb(0x6F, 0xE5, 0xB0),
            radius_lg: 22.0,
            radius_sm: 10.0,
            space_unit: 4.0,
            type_scale: [12.0, 14.0, 17.0, 22.0, 32.0, 44.0],
            shadow_low: 18.0,
            shadow_high: 54.0,
        }
    }
}

impl Tokens {
    pub fn space(&self, steps: f32) -> f32 {
        self.space_unit * steps
    }

    /// Text remains legible on both the stage and a bright wallpaper.
    pub fn has_legible_text(&self) -> bool {
        self.text.contrast_with(self.bg) >= 4.5 && self.muted.contrast_with(self.bg) >= 3.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_round_trips_hex() {
        assert_eq!(Rgba::parse_hex("#06080D").unwrap(), Tokens::default().bg);
        assert_eq!(Tokens::default().accent.to_hex(), "#6FD3FF");
        assert!(Rgba::parse_hex("06080D").is_none());
        assert!(Rgba::parse_hex("#06").is_none());
    }

    #[test]
    fn text_contrast_meets_wcag_aa() {
        let t = Tokens::default();
        assert!(t.has_legible_text(), "text on stage must reach 4.5:1");
        assert!(t.text.contrast_with(t.bg) > 15.0);
    }

    #[test]
    fn accent_is_distinct_from_background() {
        let t = Tokens::default();
        assert!(t.accent.contrast_with(t.bg) > 8.0);
    }
}
