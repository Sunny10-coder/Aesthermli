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

/// A window rectangle as `(left, top, right, bottom)`.
pub type Rect = (i32, i32, i32, i32);

/// True when `window` covers the whole `monitor`.
///
/// Measured against the monitor's full extent, not its work area: a maximised
/// window stops at the taskbar and is not full screen, while a game or a
/// full-screen video covers every pixel. Two pixels of slack absorb the border
/// adjustment Windows applies to borderless full-screen windows.
pub fn covers_monitor(window: Rect, monitor: Rect) -> bool {
    const SLACK: i32 = 2;
    let non_empty = window.2 > window.0 && window.3 > window.1;
    non_empty
        && window.0 <= monitor.0 + SLACK
        && window.1 <= monitor.1 + SLACK
        && window.2 >= monitor.2 - SLACK
        && window.3 >= monitor.3 - SLACK
}

/// Ordinal of `handle` among `monitors`, ordered left-to-right then top-to-bottom.
///
/// `monitors` holds `(handle, left, top)`. An unknown handle is monitor 0, so a
/// window is never dropped for lack of a monitor.
pub fn monitor_ordinal(monitors: &[(usize, i32, i32)], handle: usize) -> usize {
    let mut ordered = monitors.to_vec();
    ordered.sort_by_key(|m| (m.1, m.2));
    ordered
        .iter()
        .position(|m| m.0 == handle)
        .unwrap_or_default()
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
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, GWL_EXSTYLE,
        WS_EX_TOOLWINDOW,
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

    unsafe fn monitor_of(hwnd: HWND) -> Option<(usize, Rect)> {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if monitor.0.is_null() {
            return None;
        }
        let mut info = windows::Win32::Graphics::Gdi::MONITORINFO {
            cbSize: std::mem::size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32,
            ..Default::default()
        };
        if !windows::Win32::Graphics::Gdi::GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let rc = info.rcMonitor;
        Some((monitor.0 as usize, (rc.left, rc.top, rc.right, rc.bottom)))
    }

    /// Every monitor as `(handle, left, top)`, for the ordinal lookup.
    unsafe fn monitors() -> Vec<(usize, i32, i32)> {
        unsafe extern "system" fn visit(
            monitor: windows::Win32::Graphics::Gdi::HMONITOR,
            _hdc: windows::Win32::Graphics::Gdi::HDC,
            _rect: *mut RECT,
            data: LPARAM,
        ) -> BOOL {
            let out = &mut *(data.0 as *mut Vec<(usize, i32, i32)>);
            let mut info = windows::Win32::Graphics::Gdi::MONITORINFO {
                cbSize: std::mem::size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32,
                ..Default::default()
            };
            if windows::Win32::Graphics::Gdi::GetMonitorInfoW(monitor, &mut info).as_bool() {
                out.push((monitor.0 as usize, info.rcMonitor.left, info.rcMonitor.top));
            }
            BOOL(1)
        }
        let mut out: Vec<(usize, i32, i32)> = Vec::new();
        let _ = windows::Win32::Graphics::Gdi::EnumDisplayMonitors(
            None,
            None,
            Some(visit),
            LPARAM(&mut out as *mut Vec<(usize, i32, i32)> as isize),
        );
        out
    }

    struct Scan {
        monitors: Vec<(usize, i32, i32)>,
        windows: Vec<WindowInfo>,
    }

    unsafe fn collect(hwnd: HWND, scan: &mut Scan) {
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
        // A maximised window's rectangle overhangs its monitor by the invisible
        // resize border, so it would read as full screen; `IsZoomed` separates
        // the two, and a maximised window stops at the taskbar anyway.
        let maximized = IsZoomed(hwnd).as_bool();
        let rect = window_rect(hwnd).unwrap_or((0, 0, 0, 0));
        let monitor = monitor_of(hwnd);
        let fullscreen = !minimized
            && !maximized
            && monitor.map(|(_, area)| covers_monitor(rect, area)) == Some(true);
        let ordinal = monitor
            .map(|(handle, _)| monitor_ordinal(&scan.monitors, handle))
            .unwrap_or_default();
        scan.windows.push(WindowInfo {
            id: hwnd.0 as usize as u64,
            app_id,
            title: text,
            minimized,
            monitor: ordinal,
            fullscreen,
        });
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let scan = &mut *(lparam.0 as *mut Scan);
        collect(hwnd, scan);
        BOOL(1)
    }

    pub fn list_windows() -> Vec<WindowInfo> {
        let mut scan = Scan {
            monitors: Vec::new(),
            windows: Vec::new(),
        };
        unsafe {
            scan.monitors = monitors();
            let _ = EnumWindows(Some(enum_proc), LPARAM(&mut scan as *mut Scan as isize));
        }
        scan.windows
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

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: Rect = (0, 0, 1920, 1080);

    #[test]
    fn a_window_covering_the_monitor_is_full_screen() {
        assert!(covers_monitor((0, 0, 1920, 1080), MONITOR));
        assert!(covers_monitor((-8, -8, 1928, 1088), MONITOR));
    }

    #[test]
    fn an_ordinary_window_is_not_full_screen() {
        assert!(!covers_monitor((100, 100, 900, 700), MONITOR));
        assert!(!covers_monitor((0, 0, 1280, 720), MONITOR));
    }

    #[test]
    fn a_window_stopping_at_the_taskbar_is_not_full_screen() {
        assert!(!covers_monitor((0, 0, 1920, 1040), MONITOR));
    }

    #[test]
    fn a_second_monitor_has_its_own_full_screen_extent() {
        let second = (1920, 0, 3840, 1080);
        assert!(covers_monitor((1920, 0, 3840, 1080), second));
        assert!(!covers_monitor((0, 0, 1920, 1080), second));
    }

    #[test]
    fn monitors_are_ordered_left_to_right_then_top_to_bottom() {
        let monitors = [
            (7usize, 1920, 0),
            (3usize, 0, 0),
            (9usize, 3840, 0),
            (4usize, 0, 1080),
        ];
        assert_eq!(monitor_ordinal(&monitors, 3), 0);
        assert_eq!(monitor_ordinal(&monitors, 4), 1);
        assert_eq!(monitor_ordinal(&monitors, 7), 2);
        assert_eq!(monitor_ordinal(&monitors, 9), 3);
    }

    #[test]
    fn an_unknown_monitor_falls_back_to_the_first() {
        assert_eq!(monitor_ordinal(&[(1, 0, 0)], 99), 0);
        assert_eq!(monitor_ordinal(&[], 99), 0);
    }
}
