//! Settings and profiles: the appearance model behind the settings app.
//!
//! [`Preview`] is what the live glass pane renders: it is derived from the
//! config, validated, and written back with [`Preview::apply`]. [`Profiles`]
//! stores named complete configs so a switch changes material, accent, motion
//! and launcher behaviour in one step.

use aether_core::config::Config;
use aether_core::tokens::Rgba;
use aether_glass::MaterialId;

/// A validated appearance selection, ready to render.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preview {
    pub material: MaterialId,
    pub accent: Rgba,
    pub adaptive_tint: bool,
    pub reduce_motion: bool,
}

impl Default for Preview {
    fn default() -> Self {
        Preview::from_config(&Config::default())
    }
}

impl Preview {
    /// Reads the config, falling back to the design gloss when a value is
    /// unknown rather than failing the settings app.
    pub fn from_config(config: &Config) -> Preview {
        Preview {
            material: MaterialId::from_id(&config.appearance.material)
                .unwrap_or(MaterialId::LiquidGlass),
            accent: parse_hex(&config.appearance.accent)
                .unwrap_or_else(|| aether_core::Tokens::default().accent),
            adaptive_tint: config.appearance.adaptive_tint,
            reduce_motion: config.appearance.reduce_motion,
        }
    }

    /// Writes the selection back into the config.
    pub fn apply(&self, config: &mut Config) {
        config.appearance.material = self.material.id().to_string();
        config.appearance.accent = format!(
            "#{:02X}{:02X}{:02X}",
            (self.accent.r * 255.0).round() as u8,
            (self.accent.g * 255.0).round() as u8,
            (self.accent.b * 255.0).round() as u8
        );
        config.appearance.adaptive_tint = self.adaptive_tint;
        config.appearance.reduce_motion = self.reduce_motion;
    }

    /// Cycles through the glass presets, for a "next material" control.
    pub fn cycle_material(&mut self) -> MaterialId {
        let all = materials();
        let index = all.iter().position(|m| *m == self.material).unwrap_or(0);
        self.material = all[(index + 1) % all.len()];
        self.material
    }

    /// True when this selection would not change the saved config.
    pub fn is_saved(&self, config: &Config) -> bool {
        Preview::from_config(config) == *self
    }
}

/// Every material the settings app offers.
pub fn materials() -> Vec<MaterialId> {
    MaterialId::ALL.to_vec()
}

/// `#RRGGBB` (or `RRGGBB`) to a colour; `None` when malformed. An empty string
/// means "use the design accent".
pub fn parse_hex(text: &str) -> Option<Rgba> {
    let hex = text.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Rgba::rgb(r, g, b))
}

/// Named configs: "default" always exists and cannot be deleted.
#[derive(Debug, Clone)]
pub struct Profiles {
    entries: Vec<(String, Config)>,
    active: String,
}

impl Default for Profiles {
    fn default() -> Self {
        Profiles {
            entries: vec![("Default".to_string(), Config::default())],
            active: "Default".to_string(),
        }
    }
}

impl Profiles {
    pub fn names(&self) -> Vec<&str> {
        self.entries.iter().map(|(name, _)| name.as_str()).collect()
    }

    pub fn active(&self) -> &str {
        &self.active
    }

    pub fn config(&self, name: &str) -> Option<&Config> {
        self.entries
            .iter()
            .find(|(entry, _)| entry == name)
            .map(|(_, config)| config)
    }

    /// Saves (or overwrites) a profile. Returns false when the name is empty.
    pub fn save(&mut self, name: &str, config: &Config) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        match self.entries.iter_mut().find(|(entry, _)| entry == name) {
            Some((_, stored)) => *stored = config.clone(),
            None => self.entries.push((name.to_string(), config.clone())),
        }
        true
    }

    /// Switches to a profile and returns the config to apply.
    pub fn switch(&mut self, name: &str) -> Option<Config> {
        let config = self.config(name)?.clone();
        self.active = name.to_string();
        Some(config)
    }

    /// Deletes a profile; the active one and "Default" are kept.
    pub fn delete(&mut self, name: &str) -> bool {
        if name == "Default" || name == self.active {
            return false;
        }
        let before = self.entries.len();
        self.entries.retain(|(entry, _)| entry != name);
        before != self.entries.len()
    }

    /// Renames a profile, keeping it active if it was.
    pub fn rename(&mut self, from: &str, to: &str) -> bool {
        let to = to.trim();
        if to.is_empty() || from == "Default" || self.config(to).is_some() {
            return false;
        }
        match self.entries.iter_mut().find(|(entry, _)| entry == from) {
            Some((entry, _)) => {
                *entry = to.to_string();
                if self.active == from {
                    self.active = to.to_string();
                }
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_round_trips_through_config() {
        let preview = Preview {
            material: MaterialId::FrostedGlass,
            accent: Rgba::rgb(0x21, 0x63, 0x9B),
            reduce_motion: true,
            ..Preview::default()
        };
        let mut config = Config::default();
        preview.apply(&mut config);
        assert_eq!(config.appearance.material, "frosted_glass");
        assert_eq!(config.appearance.accent, "#21639B");
        assert_eq!(Preview::from_config(&config), preview);
        assert!(preview.is_saved(&config));
    }

    #[test]
    fn unknown_material_and_accent_fall_back() {
        let mut config = Config::default();
        config.appearance.material = "not-a-material".into();
        config.appearance.accent = "nope".into();
        let preview = Preview::from_config(&config);
        assert_eq!(preview.material, MaterialId::LiquidGlass);
        assert_eq!(preview.accent, aether_core::Tokens::default().accent);
    }

    #[test]
    fn hex_parsing_accepts_both_forms_and_rejects_junk() {
        assert_eq!(parse_hex("#FF8800"), Some(Rgba::rgb(255, 136, 0)));
        assert_eq!(parse_hex("ff8800"), Some(Rgba::rgb(255, 136, 0)));
        assert_eq!(parse_hex("#GG8800"), None);
        assert_eq!(parse_hex("#FFF"), None);
        assert_eq!(parse_hex(""), None);
    }

    #[test]
    fn cycling_visits_every_material_then_wraps() {
        let mut preview = Preview::default();
        let total = materials().len();
        let first = preview.material;
        for _ in 0..total {
            preview.cycle_material();
        }
        assert_eq!(preview.material, first);
    }

    #[test]
    fn profiles_save_switch_and_protect_default() {
        let mut profiles = Profiles::default();
        let mut dark = Config::default();
        dark.appearance.material = "obsidian".into();
        assert!(profiles.save("Night", &dark));
        assert_eq!(profiles.names(), vec!["Default", "Night"]);
        let applied = profiles.switch("Night").unwrap();
        assert_eq!(applied.appearance.material, "obsidian");
        assert_eq!(profiles.active(), "Night");
        assert!(
            !profiles.delete("Night"),
            "active profile cannot be deleted"
        );
        profiles.switch("Default");
        assert!(!profiles.delete("Default"));
        assert!(profiles.delete("Night"));
        assert!(profiles.switch("Night").is_none());
    }

    #[test]
    fn saving_an_existing_profile_overwrites_it() {
        let mut profiles = Profiles::default();
        let mut config = Config::default();
        config.appearance.material = "frosted_glass".into();
        profiles.save("Work", &config);
        config.appearance.material = "obsidian".into();
        profiles.save("Work", &config);
        assert_eq!(profiles.names().len(), 2);
        assert_eq!(
            profiles.config("Work").unwrap().appearance.material,
            "obsidian"
        );
    }

    #[test]
    fn rename_rules() {
        let mut profiles = Profiles::default();
        let config = Config::default();
        profiles.save("Game", &config);
        assert!(profiles.rename("Game", "Play"));
        assert!(profiles.config("Play").is_some());
        assert!(!profiles.rename("Play", "Default"));
        assert!(!profiles.rename("Default", "Root"));
    }
}
