//! Applying workspace layouts to real windows.
//!
//! The window manager's own model decides *where* a window goes; this module is
//! the only place that touches a window handle. Every call reports whether the OS
//! accepted it, so the UI can say "could not move" instead of pretending.

use aether_wm::Placement;

/// Moves and resizes a window to an exact rectangle.
pub fn apply(placement: &Placement) -> bool {
    imp::apply(placement)
}

/// Minimises or restores a window.
pub fn set_minimized(window: u64, minimized: bool) -> bool {
    imp::set_minimized(window, minimized)
}

/// Brings a window to the foreground.
pub fn focus(window: u64) -> bool {
    imp::focus(window)
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub fn apply(_placement: &Placement) -> bool {
        false
    }

    pub fn set_minimized(_window: u64, _minimized: bool) -> bool {
        false
    }

    pub fn focus(_window: u64) -> bool {
        false
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetForegroundWindow, SetWindowPos, ShowWindow, SWP_NOACTIVATE, SWP_NOZORDER, SW_MINIMIZE,
        SW_RESTORE,
    };

    fn handle(window: u64) -> HWND {
        HWND(window as usize as *mut core::ffi::c_void)
    }

    pub fn apply(placement: &Placement) -> bool {
        unsafe {
            SetWindowPos(
                handle(placement.window),
                None,
                placement.x,
                placement.y,
                placement.w,
                placement.h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .is_ok()
        }
    }

    pub fn set_minimized(window: u64, minimized: bool) -> bool {
        let command = if minimized { SW_MINIMIZE } else { SW_RESTORE };
        unsafe { ShowWindow(handle(window), command).as_bool() }
    }

    pub fn focus(window: u64) -> bool {
        unsafe { SetForegroundWindow(handle(window)).as_bool() }
    }
}
