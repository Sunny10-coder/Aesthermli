//! AETHER Glass: one material language for every surface.
//!
//! A material is a small set of optical parameters — tint, refraction, dispersion,
//! blur, Fresnel rim and specular — shared by the GPU shader and the CPU reference
//! rasterizer, so the settings preview matches the desktop exactly.

pub mod optics;
pub mod reference;
pub mod shader;

use aether_core::Rgba;
use serde::{Deserialize, Serialize};

/// The twelve shipped materials from the brief. Ids are stable and appear in
/// `aether.toml`. `Custom` is the editable starting point for user materials.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialId {
    CrystalClear,
    LiquidGlass,
    FrostedGlass,
    DarkObsidian,
    Graphite,
    Aurora,
    PearlWhite,
    MidnightBlue,
    Titanium,
    TransparentMinimal,
    CyberGlass,
    Custom,
}

impl MaterialId {
    pub const ALL: [MaterialId; 12] = [
        MaterialId::CrystalClear,
        MaterialId::LiquidGlass,
        MaterialId::FrostedGlass,
        MaterialId::DarkObsidian,
        MaterialId::Graphite,
        MaterialId::Aurora,
        MaterialId::PearlWhite,
        MaterialId::MidnightBlue,
        MaterialId::Titanium,
        MaterialId::TransparentMinimal,
        MaterialId::CyberGlass,
        MaterialId::Custom,
    ];

    pub fn id(self) -> &'static str {
        match self {
            MaterialId::CrystalClear => "crystal_clear",
            MaterialId::LiquidGlass => "liquid_glass",
            MaterialId::FrostedGlass => "frosted_glass",
            MaterialId::DarkObsidian => "dark_obsidian",
            MaterialId::Graphite => "graphite",
            MaterialId::Aurora => "aurora",
            MaterialId::PearlWhite => "pearl_white",
            MaterialId::MidnightBlue => "midnight_blue",
            MaterialId::Titanium => "titanium",
            MaterialId::TransparentMinimal => "transparent_minimal",
            MaterialId::CyberGlass => "cyber_glass",
            MaterialId::Custom => "custom",
        }
    }

    pub fn from_id(id: &str) -> Option<MaterialId> {
        MaterialId::ALL.into_iter().find(|m| m.id() == id)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            MaterialId::CrystalClear => "Crystal Clear",
            MaterialId::LiquidGlass => "Liquid Glass",
            MaterialId::FrostedGlass => "Frosted Glass",
            MaterialId::DarkObsidian => "Dark Obsidian",
            MaterialId::Graphite => "Graphite",
            MaterialId::Aurora => "Aurora",
            MaterialId::PearlWhite => "Pearl White",
            MaterialId::MidnightBlue => "Midnight Blue",
            MaterialId::Titanium => "Titanium",
            MaterialId::TransparentMinimal => "Transparent Minimal",
            MaterialId::CyberGlass => "Cyber Glass",
            MaterialId::Custom => "Custom Material",
        }
    }

    /// Short line for the material picker.
    pub fn description(self) -> &'static str {
        match self {
            MaterialId::CrystalClear => {
                "Sharpest bend and a wide colour split, for photo and colour work."
            }
            MaterialId::LiquidGlass => {
                "The AETHER default: clear centre, lit edges, real refraction."
            }
            MaterialId::FrostedGlass => "Heavy blur, no colour split; the calmest reading surface.",
            MaterialId::DarkObsidian => "Near-opaque black glass with a thin rim light.",
            MaterialId::Graphite => {
                "Neutral grey, low chroma, for long sessions on bright screens."
            }
            MaterialId::Aurora => "Cool cyan shift with wide chromatic edges.",
            MaterialId::PearlWhite => "Warm milk glass, high brightness, soft shadow.",
            MaterialId::MidnightBlue => {
                "Deep blue tint, quiet contrast, good for code and terminals."
            }
            MaterialId::Titanium => "Brushed-metal sheen with a tight specular streak.",
            MaterialId::TransparentMinimal => "Almost clear: minimal tint, light rim, no grain.",
            MaterialId::CyberGlass => {
                "Accent-lit rim with saturated edges, for the dock and notch."
            }
            MaterialId::Custom => "Your own starting point: every optical value is editable.",
        }
    }

    pub fn spec(self) -> GlassSpec {
        use MaterialId::*;
        let base = GlassSpec::default();
        match self {
            LiquidGlass => base,
            CrystalClear => GlassSpec {
                tint: Rgba::rgba(0xFF, 0xFF, 0xFF, 0.03),
                tint_strength: 0.08,
                blur_px: 5.0,
                refraction_px: 36.0,
                dispersion: 2.0,
                fresnel_power: 4.2,
                rim_strength: 0.52,
                specular: 0.9,
                grain: 0.003,
                saturation: 1.18,
                brightness: 1.04,
                adaptive: true,
            },
            FrostedGlass => GlassSpec {
                tint: Rgba::rgba(0xFF, 0xFF, 0xFF, 0.15),
                tint_strength: 0.35,
                blur_px: 42.0,
                refraction_px: 8.0,
                dispersion: 0.0,
                fresnel_power: 2.0,
                rim_strength: 0.22,
                specular: 0.3,
                grain: 0.03,
                saturation: 0.92,
                brightness: 1.0,
                adaptive: true,
            },
            DarkObsidian => GlassSpec {
                tint: Rgba::rgba(0x02, 0x03, 0x06, 0.42),
                tint_strength: 0.62,
                blur_px: 22.0,
                refraction_px: 18.0,
                dispersion: 0.3,
                fresnel_power: 5.0,
                rim_strength: 0.18,
                specular: 0.25,
                grain: 0.008,
                saturation: 0.9,
                brightness: 0.88,
                adaptive: false,
            },
            Graphite => GlassSpec {
                tint: Rgba::rgba(0x1A, 0x1D, 0x22, 0.3),
                tint_strength: 0.5,
                blur_px: 24.0,
                refraction_px: 16.0,
                dispersion: 0.2,
                fresnel_power: 3.6,
                rim_strength: 0.2,
                specular: 0.35,
                grain: 0.02,
                saturation: 0.85,
                brightness: 0.95,
                adaptive: true,
            },
            Aurora => GlassSpec {
                tint: Rgba::rgba(0x6F, 0xD3, 0xFF, 0.12),
                tint_strength: 0.22,
                blur_px: 30.0,
                refraction_px: 26.0,
                dispersion: 2.4,
                fresnel_power: 3.0,
                rim_strength: 0.45,
                specular: 0.6,
                grain: 0.012,
                saturation: 1.22,
                brightness: 1.02,
                adaptive: true,
            },
            PearlWhite => GlassSpec {
                tint: Rgba::rgba(0xFF, 0xF6, 0xE8, 0.2),
                tint_strength: 0.3,
                blur_px: 36.0,
                refraction_px: 10.0,
                dispersion: 0.2,
                fresnel_power: 2.4,
                rim_strength: 0.32,
                specular: 0.5,
                grain: 0.018,
                saturation: 0.95,
                brightness: 1.07,
                adaptive: true,
            },
            MidnightBlue => GlassSpec {
                tint: Rgba::rgba(0x0E, 0x2A, 0x5C, 0.3),
                tint_strength: 0.5,
                blur_px: 26.0,
                refraction_px: 20.0,
                dispersion: 0.5,
                fresnel_power: 3.2,
                rim_strength: 0.3,
                specular: 0.45,
                grain: 0.01,
                saturation: 1.1,
                brightness: 0.98,
                adaptive: true,
            },
            Titanium => GlassSpec {
                tint: Rgba::rgba(0xB8, 0xC0, 0xCC, 0.18),
                tint_strength: 0.32,
                blur_px: 16.0,
                refraction_px: 14.0,
                dispersion: 0.15,
                fresnel_power: 4.0,
                rim_strength: 0.45,
                specular: 0.8,
                grain: 0.006,
                saturation: 0.9,
                brightness: 1.02,
                adaptive: true,
            },
            TransparentMinimal => GlassSpec {
                tint: Rgba::rgba(0xFF, 0xFF, 0xFF, 0.02),
                tint_strength: 0.05,
                blur_px: 8.0,
                refraction_px: 10.0,
                dispersion: 0.0,
                fresnel_power: 2.2,
                rim_strength: 0.14,
                specular: 0.18,
                grain: 0.0,
                saturation: 1.0,
                brightness: 1.0,
                adaptive: true,
            },
            CyberGlass => GlassSpec {
                tint: Rgba::rgba(0x00, 0xE5, 0xFF, 0.1),
                tint_strength: 0.2,
                blur_px: 30.0,
                refraction_px: 26.0,
                dispersion: 1.6,
                fresnel_power: 1.8,
                rim_strength: 0.85,
                specular: 0.65,
                grain: 0.0,
                saturation: 1.35,
                brightness: 1.05,
                adaptive: true,
            },
            Custom => GlassSpec {
                tint: Rgba::rgba(0xFF, 0xFF, 0xFF, 0.1),
                tint_strength: 0.2,
                blur_px: 24.0,
                refraction_px: 18.0,
                dispersion: 0.6,
                fresnel_power: 3.0,
                rim_strength: 0.35,
                specular: 0.5,
                grain: 0.012,
                saturation: 1.1,
                brightness: 1.02,
                adaptive: true,
            },
        }
    }
}

/// Optical parameters for one glass surface. Additive to the shared tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlassSpec {
    pub tint: Rgba,
    /// Strength of the tint over the blurred backdrop, 0..1.
    pub tint_strength: f32,
    /// Backdrop blur radius in pixels.
    pub blur_px: f32,
    /// Maximum backdrop displacement at the lens edge, in pixels.
    pub refraction_px: f32,
    /// Red/blue split of the displacement, in pixels.
    pub dispersion: f32,
    /// Fresnel falloff exponent; 0 disables the rim.
    pub fresnel_power: f32,
    /// Rim light intensity, 0..1.
    pub rim_strength: f32,
    /// Top-left specular streak intensity, 0..1.
    pub specular: f32,
    /// Film grain amount, 0..0.05.
    pub grain: f32,
    pub saturation: f32,
    pub brightness: f32,
    /// Pulls the tint towards the complement of the backdrop luminance.
    pub adaptive: bool,
}

impl Default for GlassSpec {
    fn default() -> Self {
        GlassSpec {
            tint: Rgba::rgba(0xFF, 0xFF, 0xFF, 0.06),
            tint_strength: 0.12,
            blur_px: 18.0,
            refraction_px: 22.0,
            dispersion: 0.6,
            fresnel_power: 3.0,
            rim_strength: 0.35,
            specular: 0.5,
            grain: 0.012,
            saturation: 1.1,
            brightness: 1.02,
            adaptive: true,
        }
    }
}

impl GlassSpec {
    /// Clamps user edits into ranges the shader and renderer support.
    pub fn sanitized(mut self) -> GlassSpec {
        self.tint_strength = self.tint_strength.clamp(0.0, 1.0);
        self.blur_px = self.blur_px.clamp(0.0, 96.0);
        self.refraction_px = self.refraction_px.clamp(0.0, 64.0);
        self.dispersion = self.dispersion.clamp(0.0, 6.0);
        self.fresnel_power = self.fresnel_power.clamp(0.0, 8.0);
        self.rim_strength = self.rim_strength.clamp(0.0, 1.0);
        self.specular = self.specular.clamp(0.0, 1.0);
        self.grain = self.grain.clamp(0.0, 0.05);
        self.saturation = self.saturation.clamp(0.0, 2.0);
        self.brightness = self.brightness.clamp(0.5, 1.5);
        self
    }
}

/// Resolves the configured material id, falling back to the default with a warning id.
pub fn material_for(id: &str) -> (MaterialId, bool) {
    match MaterialId::from_id(id) {
        Some(m) => (m, true),
        None => (MaterialId::LiquidGlass, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_twelve_materials_have_unique_stable_ids() {
        let mut seen = std::collections::HashSet::new();
        for m in MaterialId::ALL {
            assert!(seen.insert(m.id()), "duplicate id {}", m.id());
            assert_eq!(MaterialId::from_id(m.id()), Some(m));
            assert!(!m.display_name().is_empty());
        }
        assert_eq!(seen.len(), 12);
    }

    #[test]
    fn brief_material_names_are_present() {
        let names: Vec<&str> = MaterialId::ALL.iter().map(|m| m.display_name()).collect();
        for required in [
            "Crystal Clear",
            "Liquid Glass",
            "Frosted Glass",
            "Dark Obsidian",
            "Graphite",
            "Aurora",
            "Pearl White",
            "Midnight Blue",
            "Titanium",
            "Transparent Minimal",
            "Cyber Glass",
            "Custom Material",
        ] {
            assert!(names.contains(&required), "missing material {required}");
        }
    }

    #[test]
    fn unknown_material_falls_back() {
        assert_eq!(material_for("glass_2000"), (MaterialId::LiquidGlass, false));
        assert_eq!(
            material_for("crystal_clear"),
            (MaterialId::CrystalClear, true)
        );
    }

    #[test]
    fn presets_are_visibly_distinct() {
        let specs: Vec<_> = MaterialId::ALL.iter().map(|m| m.spec()).collect();
        for i in 0..specs.len() {
            for j in (i + 1)..specs.len() {
                let a = specs[i];
                let b = specs[j];
                let differs = (a.refraction_px - b.refraction_px).abs() > 0.5
                    || (a.blur_px - b.blur_px).abs() > 0.5
                    || (a.tint_strength - b.tint_strength).abs() > 0.02
                    || (a.rim_strength - b.rim_strength).abs() > 0.02;
                assert!(
                    differs,
                    "materials {} and {} are indistinguishable",
                    MaterialId::ALL[i].id(),
                    MaterialId::ALL[j].id()
                );
            }
        }
    }

    #[test]
    fn sanitize_clamps_out_of_range_edits() {
        let spec = GlassSpec {
            blur_px: 500.0,
            dispersion: -3.0,
            grain: 1.0,
            ..Default::default()
        };
        let s = spec.sanitized();
        assert_eq!(s.blur_px, 96.0);
        assert_eq!(s.dispersion, 0.0);
        assert_eq!(s.grain, 0.05);
    }
}
