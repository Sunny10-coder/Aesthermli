//! Discovered applications, with a real parser for Linux desktop entries and a
//! Start Menu scan on Windows.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct DiscoveredApp {
    pub name: String,
    pub path: String,
    pub source: String,
}

/// Scans the platform's application locations. Missing directories are normal.
pub fn discover_apps() -> Vec<DiscoveredApp> {
    let mut apps = Vec::new();
    #[cfg(windows)]
    {
        for dir in windows_app_dirs() {
            scan_windows_dir(&dir, &mut apps);
        }
    }
    #[cfg(target_os = "linux")]
    {
        for dir in linux_app_dirs() {
            scan_linux_dir(&dir, &mut apps);
        }
    }
    #[cfg(target_os = "macos")]
    {
        for dir in [
            PathBuf::from("/Applications"),
            PathBuf::from("/System/Applications"),
        ] {
            scan_macos_dir(&dir, &mut apps);
        }
    }
    apps.sort_by_cached_key(|a| a.name.to_lowercase());
    apps.dedup_by(|a, b| a.path == b.path);
    apps
}

/// Parses a `.desktop` entry. Returns `None` for non-app or hidden entries.
pub fn parse_desktop_entry(text: &str) -> Option<(String, String)> {
    let mut in_entry = false;
    let mut name = None;
    let mut exec = None;
    let mut hidden = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "Name" if name.is_none() => name = Some(value.trim().to_string()),
            "Exec" if exec.is_none() => exec = Some(value.trim().to_string()),
            "NoDisplay" if value.trim().eq_ignore_ascii_case("true") => hidden = true,
            "Type" if value.trim() != "Application" => hidden = true,
            _ => {}
        }
    }
    if hidden {
        return None;
    }
    let name = name?;
    let exec = clean_exec(&exec?);
    if name.is_empty() || exec.is_empty() {
        return None;
    }
    Some((name, exec))
}

/// Strips field codes (`%U`, `%f`, …), env prefixes and quotes from Exec.
fn clean_exec(exec: &str) -> String {
    let mut tokens: Vec<&str> = exec.split_whitespace().collect();
    if tokens.first().map(|t| *t == "env").unwrap_or(false) {
        tokens.remove(0);
    }
    let out: Vec<String> = tokens
        .into_iter()
        .filter(|token| !token.starts_with('%'))
        .filter(|token| !is_env_assignment(token))
        .map(|token| token.trim_matches('"').to_string())
        .collect();
    out.join(" ")
}

fn is_env_assignment(token: &str) -> bool {
    let Some((key, value)) = token.split_once('=') else {
        return false;
    };
    let key_ok = !key.is_empty()
        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && key
            .chars()
            .next()
            .map(|c| c.is_ascii_alphabetic() || c == '_')
            .unwrap_or(false);
    // "a=b" style args that are not paths; keep things like "--flag=value".
    key_ok && !value.is_empty() && !token.contains('/') && !token.contains('\\')
}

#[cfg(target_os = "linux")]
fn linux_app_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/usr/share/applications"),
        PathBuf::from("/usr/local/share/applications"),
    ];
    if let Some(data) = dirs::data_dir_override() {
        dirs.push(data.join("applications"));
    }
    dirs
}

#[cfg(target_os = "linux")]
fn scan_linux_dir(dir: &Path, apps: &mut Vec<DiscoveredApp>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Some((name, exec)) = parse_desktop_entry(&text) {
            apps.push(DiscoveredApp {
                name,
                path: exec,
                source: "desktop".into(),
            });
        }
    }
}

#[cfg(windows)]
fn windows_app_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        dirs.push(PathBuf::from(appdata).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    if let Ok(programdata) = std::env::var("PROGRAMDATA") {
        dirs.push(PathBuf::from(programdata).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    dirs
}

#[cfg(windows)]
fn scan_windows_dir(dir: &Path, apps: &mut Vec<DiscoveredApp>) {
    use walkdir::WalkDir;
    for entry in WalkDir::new(dir).max_depth(4).into_iter().flatten() {
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext != "lnk" && ext != "exe" {
            continue;
        }
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        apps.push(DiscoveredApp {
            name,
            path: path.to_string_lossy().to_string(),
            source: "start_menu".into(),
        });
    }
}

#[cfg(target_os = "macos")]
fn scan_macos_dir(dir: &Path, apps: &mut Vec<DiscoveredApp>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("app") {
            continue;
        }
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        apps.push(DiscoveredApp {
            name,
            path: path.to_string_lossy().to_string(),
            source: "applications".into(),
        });
    }
}

/// XDG data dir without pulling the `dirs` crate into this layer.
#[cfg(target_os = "linux")]
mod dirs {
    use std::path::PathBuf;

    pub fn data_dir_override() -> Option<PathBuf> {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            return Some(PathBuf::from(xdg));
        }
        std::env::var("HOME")
            .ok()
            .map(|home| PathBuf::from(home).join(".local/share"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_normal_desktop_entry() {
        let text = "[Desktop Entry]\nType=Application\nName=Files\nExec=nautilus --new-window %U\n";
        assert_eq!(
            parse_desktop_entry(text),
            Some(("Files".into(), "nautilus --new-window".into()))
        );
    }

    #[test]
    fn skips_hidden_and_non_application_entries() {
        let hidden =
            "[Desktop Entry]\nType=Application\nName=Secret\nExec=secret\nNoDisplay=true\n";
        assert_eq!(parse_desktop_entry(hidden), None);
        let link = "[Desktop Entry]\nType=Link\nName=Website\nExec=x\nURL=https://example.com\n";
        assert_eq!(parse_desktop_entry(link), None);
        let no_exec = "[Desktop Entry]\nType=Application\nName=Broken\n";
        assert_eq!(parse_desktop_entry(no_exec), None);
    }

    #[test]
    fn exec_drops_field_codes_and_env_prefix() {
        let text = "[Desktop Entry]\nType=Application\nName=Editor\nExec=env GTK_THEME=dark code --new-window %F\n";
        assert_eq!(
            parse_desktop_entry(text),
            Some(("Editor".into(), "code --new-window".into()))
        );
    }

    #[test]
    fn ignores_localised_keys_after_name() {
        let text =
            "[Desktop Entry]\nType=Application\nName=Terminal\nName[de]=Terminal\nExec=alacritty\n";
        assert_eq!(
            parse_desktop_entry(text).map(|(n, _)| n),
            Some("Terminal".into())
        );
    }
}
