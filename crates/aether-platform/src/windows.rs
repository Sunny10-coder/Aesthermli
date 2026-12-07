//! Windows host implementation: ShellExecute for targets, documented system
//! commands, clip.exe clipboard, DWM backdrop attributes and capture exclusion.
//!
//! These are the Win32/DWM calls the brief asks for; they are exercised by the
//! Windows build and cannot be executed on the Linux CI runner.

use aether_launcher::SystemCommand;
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::process::{Command, Stdio};

use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowDisplayAffinity, SW_SHOWNORMAL, WDA_EXCLUDEFROMCAPTURE,
};

fn wide(text: &str) -> Vec<u16> {
    std::ffi::OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// SHELLEXECUTEINFOW-free shell open; also handles URLs and `ms-settings:`.
pub fn shell_open(target: &str) -> io::Result<()> {
    let file = wide(target);
    // SAFETY: the string is NUL-terminated and lives for the call.
    let result =
        unsafe { ShellExecuteW(None, None, PCWSTR(file.as_ptr()), None, None, SW_SHOWNORMAL) };
    let code = result.0 as isize;
    if code <= 32 {
        Err(io::Error::other(format!(
            "ShellExecuteW failed with code {code}"
        )))
    } else {
        Ok(())
    }
}

pub fn run_system_command(command: SystemCommand) -> io::Result<()> {
    match command {
        SystemCommand::Shutdown => Command::new("shutdown").args(["/s", "/t", "0"]).spawn(),
        SystemCommand::Restart => Command::new("shutdown").args(["/r", "/t", "0"]).spawn(),
        SystemCommand::Sleep => Command::new("rundll32.exe")
            .args(["powrprof.dll,SetSuspendState", "0", "1", "0"])
            .spawn(),
        SystemCommand::Lock => Command::new("rundll32.exe")
            .args(["user32.dll,LockWorkStation"])
            .spawn(),
        SystemCommand::TaskManager => Command::new("taskmgr.exe").spawn(),
        SystemCommand::Settings => Command::new("cmd")
            .args(["/C", "start", "", "ms-settings:"])
            .spawn(),
        SystemCommand::ControlCentre => Command::new("cmd")
            .args(["/C", "start", "", "ms-actioncenter:"])
            .spawn(),
    }
    .map(|_| ())
}

pub fn clipboard(text: &str) -> io::Result<()> {
    let mut child = Command::new("clip.exe")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes())?;
    }
    let status = child.wait()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("clip.exe exited with {status}")))
    }
}

/// Windows 11 acrylic/mica backdrop plus rounded corners, with a boolean so the
/// caller can record that the fallback path is in use.
pub fn apply_glass_window(hwnd: HWND) -> bool {
    unsafe {
        let corner = DWMWCP_ROUND;
        let rounded = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&corner) as u32,
        )
        .is_ok();
        // DWMSBT_TRANSIENTWINDOW = 3 (acrylic), Windows 11 22H2+.
        let backdrop: i32 = 3;
        let acrylic = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&backdrop) as u32,
        )
        .is_ok();
        rounded && acrylic
    }
}

/// Keeps AETHER out of screen recordings and screenshots.
pub fn exclude_from_capture(hwnd: isize) -> bool {
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).is_ok() }
}

/// Per-monitor v2 DPI awareness so the surface stays crisp across monitors.
pub fn set_dpi_awareness() -> bool {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_ok() }
}

// ---------------------------------------------------------------------------
// Phase 2: the interactive window surface.
// ---------------------------------------------------------------------------

use crate::input::Hotkey;
use crate::WorkArea;
use std::sync::mpsc::{channel, Receiver};
use windows::Win32::Foundation::{POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetMessageW, GetWindowLongPtrW, PostThreadMessageW, SetWindowLongPtrW,
    GWL_EXSTYLE, MSG, WM_HOTKEY, WM_QUIT, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

/// The effective DPI of a window (96 is 100 %; 144 is 150 %).
pub fn dpi_for_window(hwnd: isize) -> u32 {
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        96
    } else {
        dpi
    }
}

/// Scale factor for logical pixels, e.g. 1.5 at 150 %.
pub fn scale_for_window(hwnd: isize) -> f32 {
    dpi_for_window(hwnd) as f32 / 96.0
}

fn work_area_of(hmonitor: windows::Win32::Graphics::Gdi::HMONITOR) -> Option<WorkArea> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info.cbSize` is set as the API requires.
    if unsafe { GetMonitorInfoW(hmonitor, &mut info) }.as_bool() {
        let rect = info.rcWork;
        Some(WorkArea {
            x: rect.left,
            y: rect.top,
            width: rect.right - rect.left,
            height: rect.bottom - rect.top,
        })
    } else {
        None
    }
}

/// Work area of the monitor the window is on: where a summoned panel belongs.
pub fn work_area_for_window(hwnd: isize) -> Option<WorkArea> {
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    work_area_of(monitor)
}

/// Work area of the monitor under the pointer: where the next summon appears.
pub fn work_area_under_cursor() -> Option<WorkArea> {
    let mut point = POINT::default();
    // SAFETY: `point` is a valid out-parameter.
    unsafe { GetCursorPos(&mut point) }.ok()?;
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    work_area_of(monitor)
}

/// Styles that make the window a tool overlay: no taskbar button, never steals
/// focus from the app the user was typing in.
pub fn apply_overlay_styles(hwnd: isize) {
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let current = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    let overlay = WS_EX_TOOLWINDOW.0 as isize;
    unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, current | overlay) };
}

/// Clicks pass through the window when `enabled`, so the desktop behind the
/// panel keeps working while the surface is animating in or out.
pub fn set_click_through(hwnd: isize, enabled: bool) {
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let current = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    let transparent = WS_EX_TRANSPARENT.0 as isize;
    let next = if enabled {
        current | transparent
    } else {
        current & !transparent
    };
    unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next) };
}

/// Whether the window currently swallows clicks.
pub fn click_through(hwnd: isize) -> bool {
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let current = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    current & WS_EX_TRANSPARENT.0 as isize != 0
}

/// A live global shortcut on its own message thread.
///
/// `RegisterHotKey` needs a message pump, and the window's pump belongs to winit,
/// so the shortcut gets a thread of its own and reports presses over a channel.
pub struct HotkeyListener {
    thread_id: u32,
    binding: Hotkey,
    handle: Option<std::thread::JoinHandle<()>>,
}

const HOTKEY_ID: i32 = 0xA37;

impl HotkeyListener {
    /// Registers `binding` and returns a channel of presses.
    pub fn spawn(binding: Hotkey) -> std::io::Result<(HotkeyListener, Receiver<()>)> {
        let (presses_tx, presses_rx) = channel();
        let (ready_tx, ready_rx) = channel::<Result<u32, String>>();
        let handle = std::thread::Builder::new()
            .name("aether-hotkey".into())
            .spawn(move || {
                // SAFETY: this thread owns the hotkey registration and the pump.
                unsafe {
                    let thread_id = windows::Win32::System::Threading::GetCurrentThreadId();
                    if let Err(error) = RegisterHotKey(
                        HWND::default(),
                        HOTKEY_ID,
                        HOT_KEY_MODIFIERS(binding.win32_modifiers()),
                        binding.vk,
                    ) {
                        let _ = ready_tx.send(Err(error.message()));
                        return;
                    }
                    let _ = ready_tx.send(Ok(thread_id));
                    let mut message = MSG::default();
                    loop {
                        let result = GetMessageW(&mut message, HWND::default(), 0, 0);
                        if result.0 <= 0 {
                            break;
                        }
                        if message.message == WM_HOTKEY
                            && message.wParam.0 as i32 == HOTKEY_ID
                            && presses_tx.send(()).is_err()
                        {
                            break;
                        }
                    }
                    let _ = UnregisterHotKey(HWND::default(), HOTKEY_ID);
                }
            })
            .map_err(|e| std::io::Error::other(e.to_string()))?;

        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok((
                HotkeyListener {
                    thread_id,
                    binding,
                    handle: Some(handle),
                },
                presses_rx,
            )),
            Ok(Err(message)) => Err(std::io::Error::other(format!(
                "could not register {}: {message}",
                binding.label()
            ))),
            Err(_) => Err(std::io::Error::other("the hotkey thread stopped")),
        }
    }

    pub fn binding(&self) -> Hotkey {
        self.binding
    }
}

impl Drop for HotkeyListener {
    fn drop(&mut self) {
        // SAFETY: posting WM_QUIT ends the pump; the thread then unregisters.
        unsafe {
            let _ = PostThreadMessageW(
                self.thread_id,
                WM_QUIT,
                WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            );
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
