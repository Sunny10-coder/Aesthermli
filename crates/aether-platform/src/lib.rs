//! The OS boundary: launching targets, system commands, clipboard and — on
//! Windows — the glass window attributes and capture exclusion.
//!
//! The rest of AETHER talks to this crate through `aether_launcher::Host`, so the
//! UI never shells out on its own.

use aether_launcher::{Host, SystemCommand};
use std::io;
use std::path::PathBuf;

#[cfg(windows)]
pub mod capture;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

pub mod input;
pub mod process_list;
pub mod software;
pub mod sysinfo;
pub mod tray;
pub mod windows_now;
pub mod wm;

#[cfg(windows)]
pub use windows::{
    apply_glass_window, apply_overlay_styles, click_through, dpi_for_window, exclude_from_capture,
    scale_for_window, set_click_through, set_dpi_awareness, work_area_for_window,
    work_area_under_cursor, HotkeyListener,
};

/// A monitor's work area in physical pixels (the desktop minus the taskbar).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkArea {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl WorkArea {
    /// Left coordinate for a panel of `width` centred in this work area.
    pub fn centred_x(&self, width: i32) -> i32 {
        self.x + (self.width - width).max(0) / 2
    }
}

/// Capture is a Windows feature; elsewhere the shell paints the procedural backdrop.
#[cfg(not(windows))]
pub mod capture {
    use std::io;

    /// One captured desktop frame, RGBA8.
    #[derive(Debug, Clone, PartialEq)]
    pub struct FrameImage {
        pub width: u32,
        pub height: u32,
        pub rgba: Vec<u8>,
    }

    /// Capture is not available on this platform.
    pub struct MonitorCapture;

    impl MonitorCapture {
        pub fn for_monitor_under_cursor() -> io::Result<MonitorCapture> {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "desktop capture needs Windows.Graphics.Capture",
            ))
        }

        pub fn size(&self) -> (u32, u32) {
            (0, 0)
        }

        pub fn grab(&mut self) -> io::Result<Option<FrameImage>> {
            Ok(None)
        }
    }
}

/// Global hotkeys are registered with the Windows message pump; elsewhere there
/// is no listener, so the shell starts without a summon key.
#[cfg(not(windows))]
pub struct HotkeyListener;

#[cfg(not(windows))]
impl HotkeyListener {
    pub fn spawn(
        binding: crate::input::Hotkey,
    ) -> std::io::Result<(HotkeyListener, std::sync::mpsc::Receiver<()>)> {
        let _ = binding;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "global hotkeys are Windows-only",
        ))
    }

    pub fn binding(&self) -> crate::input::Hotkey {
        crate::input::Hotkey::ALT_SPACE
    }
}

/// What a launcher target actually is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Path(PathBuf),
    Url(String),
    /// A desktop-entry command line such as `code --new-window`.
    Command {
        program: String,
        args: Vec<String>,
    },
}

pub fn classify_target(target: &str) -> Target {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Target::Path(PathBuf::new());
    }
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("mailto:")
    {
        return Target::Url(trimmed.to_string());
    }
    let path = PathBuf::from(trimmed);
    if path.exists() {
        return Target::Path(path);
    }
    // Quotes are honoured here: an application installed under a path with a
    // space (or a desktop entry quoting its Exec) must reach the program intact.
    let mut tokens = aether_core::commandline::split(trimmed);
    if tokens.is_empty() {
        return Target::Path(PathBuf::from(trimmed));
    }
    let program = tokens.remove(0);
    if tokens.is_empty() {
        let quoted = PathBuf::from(&program);
        if quoted.exists() {
            return Target::Path(quoted);
        }
        return Target::Command {
            program,
            args: Vec::new(),
        };
    }
    Target::Command {
        program,
        args: tokens,
    }
}

/// The real desktop, handed to `aether_launcher::activate` and `execute`.
pub struct DesktopHost;

impl Host for DesktopHost {
    fn open(&self, target: &str) -> io::Result<()> {
        launch(target)
    }

    fn run_system(&self, command: SystemCommand) -> io::Result<()> {
        run_system_command(command)
    }

    fn copy_text(&self, text: &str) -> io::Result<()> {
        clipboard(text)
    }
}

pub fn launch(target: &str) -> io::Result<()> {
    // An empty or whitespace-only target is a caller error, not a path: the
    // shell would otherwise hand `""` to the platform opener, which succeeds on
    // some desktops (opening the home folder or a file manager) and reports
    // problems only through `xdg-open`'s exit code on others.
    if target.trim().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "empty launch target",
        ));
    }
    match classify_target(target) {
        Target::Path(path) => open_path(&path),
        Target::Url(url) => open_url(&url),
        Target::Command { program, args } => run_command(&program, &args),
    }
}

#[cfg(unix)]
fn open_path(path: &std::path::Path) -> io::Result<()> {
    unix::open_path(path)
}

#[cfg(windows)]
fn open_path(path: &std::path::Path) -> io::Result<()> {
    windows::shell_open(&path.to_string_lossy())
}

#[cfg(unix)]
fn open_url(url: &str) -> io::Result<()> {
    unix::open_url(url)
}

#[cfg(windows)]
fn open_url(url: &str) -> io::Result<()> {
    windows::shell_open(url)
}

fn run_command(program: &str, args: &[String]) -> io::Result<()> {
    if program.trim().is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty program"));
    }
    let mut command = std::process::Command::new(program);
    command.args(args);
    command.spawn().map(|_| ())
}

#[cfg(unix)]
fn run_system_command(command: SystemCommand) -> io::Result<()> {
    unix::run_system_command(command)
}

#[cfg(windows)]
fn run_system_command(command: SystemCommand) -> io::Result<()> {
    windows::run_system_command(command)
}

#[cfg(unix)]
fn clipboard(text: &str) -> io::Result<()> {
    unix::clipboard(text)
}

#[cfg(windows)]
fn clipboard(text: &str) -> io::Result<()> {
    windows::clipboard(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_paths_urls_and_commands() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("report.pdf");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(classify_target(file.to_str().unwrap()), Target::Path(file));
        assert_eq!(
            classify_target("https://example.com"),
            Target::Url("https://example.com".into())
        );
        assert_eq!(
            classify_target("code --new-window"),
            Target::Command {
                program: "code".into(),
                args: vec!["--new-window".into()]
            }
        );
        assert_eq!(classify_target("  "), Target::Path(PathBuf::new()));
    }

    #[test]
    fn keeps_a_quoted_program_path_and_its_arguments_apart() {
        assert_eq!(
            classify_target("\"/opt/My App/studio\" --flag \"a b\""),
            Target::Command {
                program: "/opt/My App/studio".into(),
                args: vec!["--flag".into(), "a b".into()],
            }
        );
        assert_eq!(
            classify_target("'C:\\Program Files\\Tool\\tool.exe' --help"),
            Target::Command {
                program: "C:\\Program Files\\Tool\\tool.exe".into(),
                args: vec!["--help".into()],
            }
        );
    }

    #[test]
    fn launching_an_empty_program_fails_cleanly() {
        let err = launch("").unwrap_err();
        assert!(err.kind() == io::ErrorKind::InvalidInput || err.kind() == io::ErrorKind::NotFound);
    }

    /// Pins the empty-target guard: a whitespace-only target must be refused as
    /// `InvalidInput` before it reaches target classification, whatever the
    /// platform opener would have done with `""` (CI runners do have
    /// `xdg-open`, so the classification path could return `Ok` there).
    #[test]
    fn whitespace_only_targets_are_refused_before_classification() {
        for target in ["", " ", "   ", "\t", "\n", " \t\n "] {
            let err = launch(target).expect_err("an empty target must not launch");
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "target {target:?}");
        }
    }

    #[test]
    fn host_maps_every_system_command() {
        // The mapping is compiled per platform; this asserts the enum is complete.
        assert_eq!(SystemCommand::ALL.len(), 7);
    }
}
