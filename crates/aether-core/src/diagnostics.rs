//! Persistent diagnostics log.
//!
//! A release build of the shell runs in the Windows GUI subsystem, where
//! `stderr` goes nowhere. Anything a person needs to report — a GPU surface that
//! would not start, a hotkey the system refused, a plugin that timed out — has
//! to reach a file instead. This module owns that file: one writer, a size cap,
//! and a rotation that keeps exactly one previous log.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Rotate once the log passes this size.
pub const MAX_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
        })
    }
}

/// An open log file inside a directory the application owns.
pub struct Diagnostics {
    path: PathBuf,
    file: Mutex<Option<File>>,
    written: Mutex<u64>,
}

impl Diagnostics {
    /// Opens (or creates) `<dir>/logs/aether.log`.
    pub fn open(dir: &Path) -> std::io::Result<Diagnostics> {
        let logs = dir.join("logs");
        fs::create_dir_all(&logs)?;
        let path = logs.join("aether.log");
        let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        Ok(Diagnostics {
            path,
            file: Mutex::new(Some(file)),
            written: Mutex::new(size),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends one line. A write failure never takes the application down.
    pub fn record(&self, level: Level, message: &str) {
        let line = format!("{} {:<5} {}\n", timestamp(), level, message);
        let over_limit = {
            let mut size = self.written.lock().unwrap_or_else(|e| e.into_inner());
            if *size + line.len() as u64 > MAX_BYTES {
                true
            } else {
                *size += line.len() as u64;
                false
            }
        };
        if over_limit {
            self.rotate();
            return self.record(level, message);
        }
        let mut guard = self.file.lock().unwrap_or_else(|e| e.into_inner());
        let Some(file) = guard.as_mut() else {
            return;
        };
        if let Err(e) = file.write_all(line.as_bytes()) {
            eprintln!("aether: cannot write {}: {e}", self.path.display());
        }
        let _ = file.flush();
    }

    fn rotate(&self) {
        let previous = self.path.with_extension("1.log");
        let _ = fs::remove_file(&previous);
        let _ = fs::rename(&self.path, &previous);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .ok();
        if let Ok(mut guard) = self.file.lock() {
            *guard = file;
        }
        if let Ok(mut size) = self.written.lock() {
            *size = 0;
        }
    }
}

/// The process-wide log, installed once at startup.
static GLOBAL: OnceLock<Diagnostics> = OnceLock::new();

/// Installs the global log; later calls keep the first one.
pub fn install(diagnostics: Diagnostics) {
    let _ = GLOBAL.set(diagnostics);
}

pub fn global() -> Option<&'static Diagnostics> {
    GLOBAL.get()
}

/// Writes to the global log when one is installed, and to `stderr` otherwise.
pub fn log(level: Level, message: impl fmt::Display) {
    let message = message.to_string();
    match global() {
        Some(diagnostics) => diagnostics.record(level, &message),
        None => eprintln!("aether: {level}: {message}"),
    }
}

/// Logs and echoes, for the debug build's console.
pub fn note(level: Level, message: impl fmt::Display) {
    let message = message.to_string();
    if cfg!(debug_assertions) {
        eprintln!("aether: {message}");
    }
    if let Some(diagnostics) = global() {
        diagnostics.record(level, &message);
    }
}

/// Routes a panic into the log before the default hook runs.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let where_ = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "unknown".into());
        let what = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".into());
        log(Level::Error, format!("panic at {where_}: {what}"));
        previous(info);
    }));
}

fn timestamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    let millis = now.subsec_millis();
    let (days, rem) = (secs / 86_400, secs % 86_400);
    let (y, m, d) = civil_from_days(days as i64);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Days since the Unix epoch to a calendar date (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_what_it_is_given() {
        let dir = tempfile::tempdir().unwrap();
        let diagnostics = Diagnostics::open(dir.path()).unwrap();
        diagnostics.record(Level::Info, "shell started");
        diagnostics.record(Level::Warn, "hotkey refused");
        let text = fs::read_to_string(diagnostics.path()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("info") && lines[0].ends_with("shell started"));
        assert!(lines[1].contains("warn") && lines[1].ends_with("hotkey refused"));
        assert!(lines[0].starts_with("20"), "timestamp first: {}", lines[0]);
    }

    #[test]
    fn creates_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let diagnostics = Diagnostics::open(&dir.path().join("profile")).unwrap();
        assert!(diagnostics.path().ends_with("logs/aether.log"));
        assert!(diagnostics.path().parent().unwrap().is_dir());
    }

    #[test]
    fn rotates_once_the_file_is_full_and_keeps_the_previous_copy() {
        let dir = tempfile::tempdir().unwrap();
        let diagnostics = Diagnostics::open(dir.path()).unwrap();
        let line = "x".repeat(4096);
        for _ in 0..(MAX_BYTES / 4096 + 2) {
            diagnostics.record(Level::Info, &line);
        }
        let previous = diagnostics.path().with_extension("1.log");
        assert!(previous.is_file(), "previous log is kept");
        let current = fs::metadata(diagnostics.path()).unwrap().len();
        assert!(current < MAX_BYTES, "current log was reset: {current}");
        assert!(fs::metadata(&previous).unwrap().len() > 0);
    }

    #[test]
    fn dates_are_calendar_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_000), (2022, 1, 8));
        assert_eq!(civil_from_days(20_694), (2026, 8, 29));
    }
}
