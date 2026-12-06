//! Unix/macOS host implementation. Commands are spawned, never evaluated by a shell.

use aether_launcher::SystemCommand;
use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, Stdio};

pub fn open_path(path: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut c = Command::new("open");
        c.arg(path);
        c
    };
    #[cfg(not(target_os = "macos"))]
    let mut command = {
        let mut c = Command::new("xdg-open");
        c.arg(path);
        c
    };
    command.spawn().map(|_| ())
}

pub fn open_url(url: &str) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut c = Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(not(target_os = "macos"))]
    let mut command = {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    command.spawn().map(|_| ())
}

/// Program and arguments for a system command on this platform.
pub fn system_program(command: SystemCommand) -> (&'static str, &'static [&'static str]) {
    #[cfg(target_os = "macos")]
    {
        match command {
            SystemCommand::Shutdown => (
                "osascript",
                &["-e", "tell app \"System Events\" to shut down"],
            ),
            SystemCommand::Restart => (
                "osascript",
                &["-e", "tell app \"System Events\" to restart"],
            ),
            SystemCommand::Sleep => ("pmset", &["sleepnow"]),
            SystemCommand::Lock => ("pmset", &["displaysleepnow"]),
            SystemCommand::TaskManager => ("open", &["-a", "Activity Monitor"]),
            SystemCommand::Settings => ("open", &["-a", "System Settings"]),
            SystemCommand::ControlCentre => ("open", &["-a", "System Settings"]),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        match command {
            SystemCommand::Shutdown => ("systemctl", &["poweroff"]),
            SystemCommand::Restart => ("systemctl", &["reboot"]),
            SystemCommand::Sleep => ("systemctl", &["suspend"]),
            SystemCommand::Lock => ("loginctl", &["lock-session"]),
            SystemCommand::TaskManager => ("gnome-system-monitor", &[]),
            SystemCommand::Settings => ("gnome-control-center", &[]),
            SystemCommand::ControlCentre => ("gnome-control-center", &["--overview"]),
        }
    }
}

pub fn run_system_command(command: SystemCommand) -> io::Result<()> {
    let (program, args) = system_program(command);
    Command::new(program).args(args).spawn().map(|_| ())
}

/// Tries Wayland, then X11, then macOS pbcopy. Fails honestly when none exists.
pub fn clipboard(text: &str) -> io::Result<()> {
    let candidates: [(&str, &[&str]); 3] = [
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("pbcopy", &[]),
    ];
    let mut last_error = None;
    for (program, args) in candidates {
        match Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
        {
            Ok(mut child) => {
                if let Some(mut stdin) = child.stdin.take() {
                    stdin.write_all(text.as_bytes())?;
                }
                let status = child.wait()?;
                if status.success() {
                    return Ok(());
                }
                last_error = Some(io::Error::other(format!("{program} exited with {status}")));
            }
            Err(e) => last_error = Some(e),
        }
    }
    Err(last_error
        .unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no clipboard tool available")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_commands_map_to_real_programs() {
        let (program, args) = system_program(SystemCommand::Shutdown);
        #[cfg(not(target_os = "macos"))]
        {
            assert_eq!(program, "systemctl");
            assert_eq!(args, ["poweroff"]);
        }
        #[cfg(target_os = "macos")]
        {
            assert_eq!(program, "osascript");
        }
    }

    #[test]
    fn settings_and_task_manager_have_targets() {
        for command in [
            SystemCommand::TaskManager,
            SystemCommand::Settings,
            SystemCommand::ControlCentre,
        ] {
            let (program, _) = system_program(command);
            assert!(!program.is_empty());
        }
    }
}
