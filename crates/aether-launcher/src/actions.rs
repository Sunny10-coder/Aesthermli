//! Actions the launcher can perform, and the host boundary they cross.
//!
//! Destructive system commands carry a confirmation flag; `execute` refuses to
//! run them unconfirmed even if a caller forgets to check. The host trait keeps
//! the launcher testable without touching the real desktop.

use std::io;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemCommand {
    Shutdown,
    Restart,
    Sleep,
    Lock,
    TaskManager,
    Settings,
    ControlCentre,
}

impl SystemCommand {
    pub const ALL: [SystemCommand; 7] = [
        SystemCommand::Shutdown,
        SystemCommand::Restart,
        SystemCommand::Sleep,
        SystemCommand::Lock,
        SystemCommand::TaskManager,
        SystemCommand::Settings,
        SystemCommand::ControlCentre,
    ];

    pub fn id(self) -> &'static str {
        match self {
            SystemCommand::Shutdown => "shutdown",
            SystemCommand::Restart => "restart",
            SystemCommand::Sleep => "sleep",
            SystemCommand::Lock => "lock",
            SystemCommand::TaskManager => "task_manager",
            SystemCommand::Settings => "settings",
            SystemCommand::ControlCentre => "control_centre",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            SystemCommand::Shutdown => "Shut down",
            SystemCommand::Restart => "Restart",
            SystemCommand::Sleep => "Sleep",
            SystemCommand::Lock => "Lock screen",
            SystemCommand::TaskManager => "Open Task Manager",
            SystemCommand::Settings => "Open Settings",
            SystemCommand::ControlCentre => "Open Control Centre",
        }
    }

    pub fn keyword(self) -> &'static str {
        match self {
            SystemCommand::Shutdown => "shutdown",
            SystemCommand::Restart => "restart",
            SystemCommand::Sleep => "sleep",
            SystemCommand::Lock => "lock",
            SystemCommand::TaskManager => "task manager",
            SystemCommand::Settings => "settings",
            SystemCommand::ControlCentre => "control centre",
        }
    }

    pub fn aliases(self) -> &'static [&'static str] {
        match self {
            SystemCommand::Shutdown => &["shut down", "power off"],
            SystemCommand::Restart => &["reboot"],
            SystemCommand::Sleep => &["suspend"],
            SystemCommand::Lock => &["lock screen"],
            SystemCommand::TaskManager => &["taskmgr", "processes"],
            SystemCommand::Settings => &["preferences"],
            SystemCommand::ControlCentre => &["control center", "quick settings"],
        }
    }

    /// Loses unsaved work in other applications.
    pub fn destructive(self) -> bool {
        matches!(self, SystemCommand::Shutdown | SystemCommand::Restart)
    }
}

/// Resolves a typed command, including unique prefixes of four characters or more.
pub fn match_command(query: &str) -> Option<SystemCommand> {
    let q = query.trim().to_lowercase();
    if q.len() < 2 {
        return None;
    }
    for command in SystemCommand::ALL {
        if q == command.keyword() || command.aliases().iter().any(|a| *a == q) {
            return Some(command);
        }
    }
    if q.len() >= 4 {
        for command in SystemCommand::ALL {
            if command.keyword().starts_with(&q) {
                return Some(command);
            }
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Open a file, folder, URL or executable target.
    Open { target: String },
    /// Put text on the clipboard.
    Copy { text: String },
    /// Run a system command; destructive ones must be confirmed by the user.
    RunSystem {
        command: SystemCommand,
        requires_confirmation: bool,
    },
}

impl Action {
    pub fn label(&self) -> String {
        match self {
            Action::Open { target } => format!("Open {target}"),
            Action::Copy { text } => format!("Copy {text}"),
            Action::RunSystem { command, .. } => command.title().to_string(),
        }
    }
}

/// The desktop boundary. Implemented by `aether-platform` for the real OS and by
/// a recording fake in tests.
pub trait Host {
    fn open(&self, target: &str) -> io::Result<()>;
    fn run_system(&self, command: SystemCommand) -> io::Result<()>;
    fn copy_text(&self, text: &str) -> io::Result<()>;
}

/// Runs an action, refusing unconfirmed destructive commands.
pub fn execute(host: &dyn Host, action: &Action) -> io::Result<()> {
    match action {
        Action::Open { target } => host.open(target),
        Action::Copy { text } => host.copy_text(text),
        Action::RunSystem {
            command,
            requires_confirmation,
        } => {
            if *requires_confirmation {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("{} requires confirmation", command.title()),
                ));
            }
            host.run_system(*command)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeHost {
        opened: std::cell::RefCell<Vec<String>>,
        systems: std::cell::RefCell<Vec<SystemCommand>>,
        copied: std::cell::RefCell<Vec<String>>,
    }

    impl FakeHost {
        fn new() -> FakeHost {
            FakeHost {
                opened: Default::default(),
                systems: Default::default(),
                copied: Default::default(),
            }
        }
    }

    impl Host for FakeHost {
        fn open(&self, target: &str) -> io::Result<()> {
            self.opened.borrow_mut().push(target.to_string());
            Ok(())
        }
        fn run_system(&self, command: SystemCommand) -> io::Result<()> {
            self.systems.borrow_mut().push(command);
            Ok(())
        }
        fn copy_text(&self, text: &str) -> io::Result<()> {
            self.copied.borrow_mut().push(text.to_string());
            Ok(())
        }
    }

    #[test]
    fn matches_keywords_aliases_and_unique_prefixes() {
        assert_eq!(match_command("shutdown"), Some(SystemCommand::Shutdown));
        assert_eq!(match_command("reboot"), Some(SystemCommand::Restart));
        assert_eq!(match_command("taskmgr"), Some(SystemCommand::TaskManager));
        assert_eq!(match_command("shut"), Some(SystemCommand::Shutdown));
        assert_eq!(match_command("pro"), None);
        assert_eq!(match_command("x"), None);
    }

    #[test]
    fn only_power_commands_are_destructive() {
        assert!(SystemCommand::Shutdown.destructive());
        assert!(SystemCommand::Restart.destructive());
        assert!(!SystemCommand::Lock.destructive());
        assert!(!SystemCommand::Sleep.destructive());
    }

    #[test]
    fn unconfirmed_destructive_action_is_refused() {
        let host = FakeHost::new();
        let action = Action::RunSystem {
            command: SystemCommand::Shutdown,
            requires_confirmation: true,
        };
        let err = execute(&host, &action).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(host.systems.borrow().is_empty());
    }

    #[test]
    fn confirmed_command_reaches_the_host() {
        let host = FakeHost::new();
        let action = Action::RunSystem {
            command: SystemCommand::Lock,
            requires_confirmation: false,
        };
        execute(&host, &action).unwrap();
        assert_eq!(host.systems.borrow().as_slice(), &[SystemCommand::Lock]);
    }
}
