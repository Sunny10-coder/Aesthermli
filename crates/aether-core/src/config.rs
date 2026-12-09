//! TOML preferences with safe defaults and atomic writes.

use crate::{CoreError, Paths, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub appearance: Appearance,
    pub launcher: Launcher,
    pub indexing: Indexing,
    pub desktop: Desktop,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct General {
    pub start_with_windows: bool,
    /// Virtual-key chord string, parsed by the platform layer.
    pub hotkey: String,
    pub startup_surface: String,
    pub confirm_destructive_actions: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Appearance {
    /// Material preset id from `aether_glass::MaterialId`.
    pub material: String,
    /// Optional accent override in `#RRGGBB`; empty means the design accent.
    pub accent: String,
    pub adaptive_tint: bool,
    pub reduce_motion: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Launcher {
    pub max_results: usize,
    pub include_system_commands: bool,
    pub confirm_shutdown: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Indexing {
    pub roots: Vec<PathBuf>,
    pub exclude: Vec<String>,
    pub max_entries: usize,
    pub follow_symlinks: bool,
    /// Seconds between background refresh passes.
    pub refresh_secs: u64,
}

/// The desktop layer's own preferences: which surfaces exist and where they sit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Desktop {
    /// The always-on-top dock strip.
    pub dock: bool,
    /// The notch card at the top of the screen.
    pub notch: bool,
    /// `bottom` (above the taskbar) or `top`.
    pub dock_edge: String,
}

impl Default for Desktop {
    fn default() -> Self {
        Desktop {
            dock: true,
            notch: true,
            dock_edge: "bottom".into(),
        }
    }
}

impl Default for General {
    fn default() -> Self {
        General {
            start_with_windows: true,
            hotkey: "Alt+Space".into(),
            startup_surface: "launcher".into(),
            confirm_destructive_actions: true,
        }
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Appearance {
            material: "liquid_glass".into(),
            accent: String::new(),
            adaptive_tint: true,
            reduce_motion: false,
        }
    }
}

impl Default for Launcher {
    fn default() -> Self {
        Launcher {
            max_results: 8,
            include_system_commands: true,
            confirm_shutdown: true,
        }
    }
}

impl Default for Indexing {
    fn default() -> Self {
        Indexing {
            roots: default_roots(),
            exclude: vec![
                "\\node_modules".into(),
                "\\.git".into(),
                "\\target".into(),
                "\\$Recycle.Bin".into(),
                "\\Windows\\WinSxS".into(),
            ],
            max_entries: 250_000,
            follow_symlinks: false,
            refresh_secs: 900,
        }
    }
}

fn default_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = dirs::home_dir() {
        for sub in ["Desktop", "Downloads", "Documents"] {
            let p = home.join(sub);
            if p.is_dir() {
                roots.push(p);
            }
        }
        if roots.is_empty() {
            roots.push(home);
        }
    }
    roots
}

impl Config {
    /// Loads the config, writing defaults on first run.
    pub fn load_or_create(paths: &Paths) -> Result<Config> {
        let path = paths.config_file();
        if path.exists() {
            let text = std::fs::read_to_string(&path)?;
            Config::from_toml(&text)
        } else {
            let config = Config::default();
            config.save(paths)?;
            Ok(config)
        }
    }

    pub fn from_toml(text: &str) -> Result<Config> {
        toml::from_str(text).map_err(CoreError::TomlDe)
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(CoreError::TomlSer)
    }

    /// Writes to a sibling temp file, fsyncs, then replaces — never a torn file.
    pub fn save(&self, paths: &Paths) -> Result<()> {
        let path = paths.config_file();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = self.to_toml()?;
        let tmp = path.with_extension("toml.tmp");
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    /// Rejects values that would break the surface (empty roots, zero results).
    pub fn validate(&self) -> Result<()> {
        if self.launcher.max_results == 0 || self.launcher.max_results > 50 {
            return Err(CoreError::Invalid(
                "launcher.max_results must be between 1 and 50".into(),
            ));
        }
        if !self.appearance.accent.is_empty()
            && crate::tokens::Rgba::parse_hex(&self.appearance.accent).is_none()
        {
            return Err(CoreError::Invalid(
                "appearance.accent must be #RRGGBB".into(),
            ));
        }
        if self.desktop.dock_edge != "bottom" && self.desktop.dock_edge != "top" {
            return Err(CoreError::Invalid(
                "desktop.dock_edge must be \"bottom\" or \"top\"".into(),
            ));
        }
        for root in &self.indexing.roots {
            if root.as_os_str().is_empty() {
                return Err(CoreError::Invalid(
                    "indexing.roots contains an empty path".into(),
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths() -> (tempfile::TempDir, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::portable(dir.path());
        (dir, paths)
    }

    #[test]
    fn creates_defaults_on_first_run_and_reloads() {
        let (_dir, paths) = temp_paths();
        let cfg = Config::load_or_create(&paths).unwrap();
        assert_eq!(cfg.general.hotkey, "Alt+Space");
        assert!(paths.config_file().exists());

        let mut changed = cfg.clone();
        changed.launcher.max_results = 12;
        changed.save(&paths).unwrap();

        let reloaded = Config::load_or_create(&paths).unwrap();
        assert_eq!(reloaded.launcher.max_results, 12);
    }

    #[test]
    fn rejects_invalid_values() {
        let mut cfg = Config::default();
        cfg.launcher.max_results = 0;
        assert!(cfg.validate().is_err());

        let mut cfg = Config::default();
        cfg.appearance.accent = "cyan".into();
        assert!(cfg.validate().is_err());

        let mut cfg = Config::default();
        cfg.appearance.accent = "#6FD3FF".into();
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn partial_toml_keeps_defaults() {
        let cfg = Config::from_toml("[launcher]\nmax_results = 5\n").unwrap();
        assert_eq!(cfg.launcher.max_results, 5);
        assert!(cfg.general.start_with_windows);
    }

    #[test]
    fn desktop_section_round_trips_and_validates() {
        let (_dir, paths) = temp_paths();
        let mut cfg = Config::default();
        cfg.desktop.dock_edge = "top".into();
        cfg.desktop.notch = false;
        cfg.save(&paths).unwrap();

        let reloaded = Config::load_or_create(&paths).unwrap();
        assert_eq!(reloaded.desktop.dock_edge, "top");
        assert!(!reloaded.desktop.notch);
        assert!(reloaded.desktop.dock);
        assert!(reloaded.validate().is_ok());

        let mut bad = Config::default();
        bad.desktop.dock_edge = "left".into();
        assert!(bad.validate().is_err());
    }

    #[test]
    fn save_leaves_no_temp_file() {
        let (_dir, paths) = temp_paths();
        Config::default().save(&paths).unwrap();
        assert!(!paths.config_file().with_extension("toml.tmp").exists());
    }
}
