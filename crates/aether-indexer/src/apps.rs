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
    dedup_apps(apps)
}

/// One entry per shortcut, later directories winning.
///
/// The XDG search path puts the user's own `applications` directory last, and a
/// file there overrides the system copy of the same name; keeping the last
/// occurrence gives that precedence. `dedup_by` cannot do this because it only
/// compares neighbours, and the list is sorted by display name, not by file.
fn dedup_apps(mut apps: Vec<DiscoveredApp>) -> Vec<DiscoveredApp> {
    let mut seen = std::collections::HashSet::new();
    apps.reverse();
    apps.retain(|app| {
        let file = Path::new(&app.path)
            .file_name()
            .map(|f| f.to_string_lossy().to_lowercase())
            .unwrap_or_else(|| app.path.to_lowercase());
        seen.insert(file)
    });
    apps.reverse();
    apps.sort_by_cached_key(|a| a.name.to_lowercase());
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
            // `Hidden=true` marks a deleted entry that overrides one lower in the
            // search path; showing it would launch an application that is gone.
            "Hidden" if value.trim().eq_ignore_ascii_case("true") => hidden = true,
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
///
/// The result is re-quoted as a command line, so an application installed under
/// `/opt/My App/app` keeps its path intact for the launcher's parser.
fn clean_exec(exec: &str) -> String {
    let tokens = aether_core::commandline::split(exec);
    let mut tokens: Vec<&String> = tokens.iter().collect();
    if tokens.first().map(|t| t.as_str() == "env").unwrap_or(false) {
        tokens.remove(0);
    }
    let out: Vec<String> = tokens
        .into_iter()
        .filter(|token| !token.starts_with('%'))
        .filter(|token| !is_env_assignment(token))
        .map(|token| aether_core::commandline::quote(token))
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

    #[test]
    fn skips_a_deleted_entry_marked_hidden() {
        let text = "[Desktop Entry]\nType=Application\nName=Gone\nExec=gone\nHidden=true\n";
        assert_eq!(parse_desktop_entry(text), None);
    }

    #[test]
    fn keeps_a_quoted_executable_path_with_spaces() {
        let text =
            "[Desktop Entry]\nType=Application\nName=Studio\nExec=\"/opt/My App/studio\" %U\n";
        assert_eq!(
            parse_desktop_entry(text),
            Some(("Studio".into(), "\"/opt/My App/studio\"".into()))
        );
    }

    #[test]
    fn a_user_entry_overrides_the_system_one() {
        let apps = vec![
            DiscoveredApp {
                name: "Browser".into(),
                path: "/usr/share/applications/browser.desktop".into(),
                source: "applications".into(),
            },
            DiscoveredApp {
                name: "Browser".into(),
                path: "/home/me/.local/share/applications/browser.desktop".into(),
                source: "applications".into(),
            },
            DiscoveredApp {
                name: "Files".into(),
                path: "/usr/share/applications/files.desktop".into(),
                source: "applications".into(),
            },
        ];
        let out = dedup_apps(apps);
        assert_eq!(out.len(), 2);
        let browser = out.iter().find(|a| a.name == "Browser").unwrap();
        assert_eq!(
            browser.path, "/home/me/.local/share/applications/browser.desktop",
            "the user's own entry wins"
        );
    }
}
