//! Real indexing for AETHER: installed applications and the filesystem.
//!
//! The indexer walks configured roots, classifies entries, writes them into the
//! SQLite store in batches and can be cancelled at any point. Search reads back
//! only what was actually on disk.

pub mod apps;
pub mod scan;
pub mod search;

use std::fmt;

pub use apps::{discover_apps, parse_desktop_entry, DiscoveredApp};
pub use scan::{Cancellation, IndexStats, Indexer, Progress};
pub use search::{search, Hit, HitKind, SearchOptions};

#[derive(Debug)]
pub enum IndexError {
    Io(std::io::Error),
    Core(aether_core::CoreError),
}

impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IndexError::Io(e) => write!(f, "index io error: {e}"),
            IndexError::Core(e) => write!(f, "index store error: {e}"),
        }
    }
}

impl std::error::Error for IndexError {}

impl From<std::io::Error> for IndexError {
    fn from(e: std::io::Error) -> Self {
        IndexError::Io(e)
    }
}

impl From<aether_core::CoreError> for IndexError {
    fn from(e: aether_core::CoreError) -> Self {
        IndexError::Core(e)
    }
}

pub type Result<T> = std::result::Result<T, IndexError>;

/// Classifies an extension into the launcher's coarse file kinds.
pub fn classify(path: &std::path::Path, is_dir: bool) -> &'static str {
    // A macOS application bundle is a directory, not a folder of files.
    let is_bundle = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("app"))
        .unwrap_or(false);
    if is_dir {
        return if is_bundle { "app" } else { "folder" };
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "heic" | "tif" | "tiff" => {
            "image"
        }
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" => "video",
        "mp3" | "flac" | "wav" | "ogg" | "m4a" | "aac" | "opus" => "audio",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "rtf" | "csv" => {
            "document"
        }
        "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "java" | "c" | "h" | "cpp" | "hpp"
        | "cs" | "rb" | "php" | "sh" | "ps1" | "toml" | "json" | "yaml" | "yml" | "html"
        | "css" | "sql" | "wgsl" => "code",
        "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" | "iso" => "archive",
        // Shortcuts that start a program count as programs, not as files to open.
        "exe" | "msi" | "lnk" | "appx" | "bat" | "cmd" | "msix" | "url" | "website" | "desktop"
        | "appimage" | "dmg" | "pkg" | "app" => "app",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn classifies_by_extension_and_directory() {
        assert_eq!(classify(Path::new("a.PNG"), false), "image");
        assert_eq!(classify(Path::new("a.pdf"), false), "document");
        assert_eq!(classify(Path::new("a.rs"), false), "code");
        assert_eq!(classify(Path::new("a.zip"), false), "archive");
        assert_eq!(classify(Path::new("a.exe"), false), "app");
        assert_eq!(classify(Path::new("a.unknownext"), false), "other");
        assert_eq!(classify(Path::new("folder"), true), "folder");
    }

    #[test]
    fn shortcuts_and_bundles_are_applications() {
        assert_eq!(classify(Path::new("Firefox.desktop"), false), "app");
        assert_eq!(classify(Path::new("app.AppImage"), false), "app");
        assert_eq!(classify(Path::new("site.url"), false), "app");
        assert_eq!(
            classify(Path::new("/Applications/Safari.app"), true),
            "app",
            "a macOS bundle is a program, not a folder"
        );
        assert_eq!(classify(Path::new("notes.app"), false), "app");
    }
}
