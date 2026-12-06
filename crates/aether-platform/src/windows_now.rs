//! Running-window enumeration for the dock.
//!
//! `list_windows` returns the windows the dock reacts to: visible, titled,
//! top-level windows with their process name, minimised state, monitor and
//! full-screen flag. On Windows it walks the desktop with `EnumWindows`; the
//! Unix build returns nothing, and the dock then shows pins only.

use aether_dock::WindowInfo;

/// Every window the dock should show. Never fabricated: an empty list means the
/// platform could not enumerate (the dock still shows pins).
pub fn list_windows() -> Vec<WindowInfo> {
    imp::list_windows()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Focused {
    pub window: u64,
    pub app_id: String,
}

/// The foreground window's app, if there is one.
pub fn focused_window() -> Option<Focused> {
    imp::focused_window()
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub fn list_windows() -> Vec<WindowInfo> {
        Vec::new()
    }

    pub fn focused_window() -> Option<Focused> {
        None
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, MAX_PATH, RECT};
    use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetWindowLongW, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_EXSTYLE, WS_EX_TOOLWINDOW,
    };

    #[allow(non_snake_case)]
    unsafe fn window_rect(hwnd: HWND) -> Option<(i32, i32, i32, i32)> {
        let mut r = RECT::default();
        if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut r).is_err() {
            return None;
        }
        Some((r.left, r.top, r.right, r.bottom))
    }

    unsafe fn process_name(pid: u32) -> Option<String> {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; MAX_PATH as usize];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buffer.as_mut_ptr()),
            &mut len,
        );
        let _ = windows::Win32::Foundation::CloseHandle(handle);
        if ok.is_err() {
            return None;
        }
        let path = String::from_utf16_lossy(&buffer[..len as usize]);
        let stem = std::path::Path::new(&path)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())?;
        Some(stem)
    }

    fn title(hwnd: HWND) -> Option<String> {
        let len = unsafe { GetWindowTextLengthW(hwnd) };
        if len <= 0 {
            return None;
        }
        let mut buffer = vec![0u16; len as usize + 1];
        let copied = unsafe { GetWindowTextW(hwnd, &mut buffer) };
        if copied <= 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buffer[..copied as usize]))
    }

    unsafe fn work_area_of(hwnd: HWND) -> (i32, i32) {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = windows::Win32::Graphics::Gdi::MONITORINFO {
            cbSize: std::mem::size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32,
            ..Default::default()
        };
        if windows::Win32::Graphics::Gdi::GetMonitorInfoW(monitor, &mut info).as_bool() {
            (info.rcMonitor.left, info.rcMonitor.top)
        } else {
            (0, 0)
        }
    }

    unsafe fn collect(hwnd: HWND, out: &mut Vec<WindowInfo>) {
        if !IsWindowVisible(hwnd).as_bool() {
            return;
        }
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex_style & WS_EX_TOOLWINDOW.0 != 0 {
            return;
        }
        let Some(text) = title(hwnd) else {
            return;
        };
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return;
        }
        let Some(app_id) = process_name(pid) else {
            return;
        };
        let minimized = IsIconic(hwnd).as_bool();
        let (left, top, right, bottom) = window_rect(hwnd).unwrap_or((0, 0, 0, 0));
        let (mx, my) = work_area_of(hwnd);
        let fullscreen =
            !minimized && (right - left) > 0 && (bottom - top) > 0 && left <= mx && top <= my;
        out.push(WindowInfo {
            id: hwnd.0 as usize as u64,
            app_id,
            title: text,
            minimized,
            monitor: 0,
            fullscreen,
        });
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let out = &mut *(lparam.0 as *mut Vec<WindowInfo>);
        collect(hwnd, out);
        BOOL(1)
    }

    pub fn list_windows() -> Vec<WindowInfo> {
        let mut windows: Vec<WindowInfo> = Vec::new();
        unsafe {
            let _ = EnumWindows(
                Some(enum_proc),
                LPARAM(&mut windows as *mut Vec<WindowInfo> as isize),
            );
        }
        windows
    }

    pub fn focused_window() -> Option<Focused> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                return None;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let app_id = process_name(pid)?;
            Some(Focused {
                window: hwnd.0 as usize as u64,
                app_id,
            })
        }
    }
}
