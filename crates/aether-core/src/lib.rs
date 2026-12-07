//! Shared foundation for AETHER OS: configuration, local store and design tokens.
//!
//! Everything that more than one surface needs lives here: where files live, how
//! preferences are stored, and what the product looks like.

pub mod commandline;
pub mod config;
pub mod db;
pub mod diagnostics;
pub mod motion;
pub mod tokens;

use std::fmt;

pub use config::{Appearance, Config, Indexing, Launcher as LauncherConfig};
pub use db::{AppRecord, Store};
pub use motion::Spring;
pub use tokens::{Rgba, Tokens};

/// One indexed file system entry, shared by the indexer, search and file engine.
#[derive(Debug, Clone, PartialEq)]
pub struct FileRecord {
    pub path: String,
    pub name: String,
    pub parent: String,
    pub size: u64,
    pub modified: u64,
    pub kind: String,
}

/// Errors raised by the shared layer.
#[derive(Debug)]
pub enum CoreError {
    Io(std::io::Error),
    Sqlite(rusqlite::Error),
    TomlDe(toml::de::Error),
    TomlSer(toml::ser::Error),
    Invalid(String),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CoreError::Io(e) => write!(f, "io error: {e}"),
            CoreError::Sqlite(e) => write!(f, "store error: {e}"),
            CoreError::TomlDe(e) => write!(f, "config parse error: {e}"),
            CoreError::TomlSer(e) => write!(f, "config write error: {e}"),
            CoreError::Invalid(m) => write!(f, "invalid value: {m}"),
        }
    }
}

impl std::error::Error for CoreError {}

impl From<std::io::Error> for CoreError {
    fn from(e: std::io::Error) -> Self {
        CoreError::Io(e)
    }
}

impl From<rusqlite::Error> for CoreError {
    fn from(e: rusqlite::Error) -> Self {
        CoreError::Sqlite(e)
    }
}

pub type Result<T> = std::result::Result<T, CoreError>;

/// Standard install locations, overridable for portable mode and tests.
#[derive(Debug, Clone)]
pub struct Paths {
    pub config_dir: std::path::PathBuf,
    pub data_dir: std::path::PathBuf,
}

impl Paths {
    /// Per-user locations: `%APPDATA%\Aether` on Windows, XDG elsewhere.
    pub fn resolve() -> Paths {
        let config_dir = dirs::config_dir()
            .unwrap_or_else(|| std::path::PathBuf::from("."))
            .join("Aether");
        let data_dir = dirs::data_dir()
            .unwrap_or_else(|| std::path::PathBuf::from("."))
            .join("Aether");
        Paths {
            config_dir,
            data_dir,
        }
    }

    /// Portable layout rooted at a directory containing `config/` and `data/`.
    pub fn portable(root: impl Into<std::path::PathBuf>) -> Paths {
        let root = root.into();
        Paths {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
        }
    }

    pub fn config_file(&self) -> std::path::PathBuf {
        self.config_dir.join("aether.toml")
    }

    pub fn database_file(&self) -> std::path::PathBuf {
        self.data_dir.join("aether.db")
    }
}

/// Seconds since the Unix epoch, saturating at zero for clocks before 1970.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
