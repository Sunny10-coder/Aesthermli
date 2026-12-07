//! The notification-area icon: show the panel, open the log, quit.
//!
//! Windows has no toolkit tray API, so this is a small hidden window with a
//! message pump on its own thread. The icon's menu posts [`TrayEvent`]s back to
//! the shell; opening the log happens on the tray thread itself.

/// What the user asked for from the tray menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// Summon the panel, the same as the global hotkey.
    Show,
    /// Stop the shell.
    Quit,
}

#[cfg(windows)]
mod imp {
    use super::TrayEvent;
    use std::io;
    use std::path::PathBuf;
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::OnceLock;
    use std::thread::JoinHandle;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
        DispatchMessageW, GetCursorPos, GetMessageW, LoadIconW, PostMessageW, PostQuitMessage,
        RegisterClassW, SetForegroundWindow, TrackPopupMenu, TranslateMessage, HMENU,
        IDI_APPLICATION, MF_SEPARATOR, MF_STRING, MSG, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE,
        WM_COMMAND, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSW, WS_EX_TOOLWINDOW,
    };

    use crate::windows::shell_open;

    const CALLBACK: u32 = WM_APP + 1;
    const ID_SHOW: usize = 1;
    const ID_LOG: usize = 2;
    const ID_QUIT: usize = 3;

    static EVENTS: OnceLock<Sender<TrayEvent>> = OnceLock::new();
    static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

    /// The thread that owns the icon; dropping it removes the icon and ends the thread.
    pub struct Tray {
        hwnd: usize,
        join: Option<JoinHandle<()>>,
    }

    impl Tray {
        pub fn spawn(log_path: PathBuf) -> io::Result<(Tray, Receiver<TrayEvent>)> {
            let (events, receiver) = channel();
            let (ready, started) = channel();
            let join = std::thread::Builder::new()
                .name("aether-tray".into())
                .spawn(move || run(log_path, events, ready))?;
            match started.recv() {
                Ok(Ok(hwnd)) => Ok((
                    Tray {
                        hwnd,
                        join: Some(join),
                    },
                    receiver,
                )),
                Ok(Err(e)) => {
                    let _ = join.join();
                    Err(e)
                }
                Err(_) => Err(io::Error::other("tray thread stopped before it started")),
            }
        }

        pub fn shutdown(&mut self) {
            unsafe {
                let _ = PostMessageW(
                    HWND(self.hwnd as *mut core::ffi::c_void),
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            self.shutdown();
        }
    }

    fn run(log_path: PathBuf, events: Sender<TrayEvent>, ready: Sender<io::Result<usize>>) {
        let _ = LOG_PATH.set(log_path);
        let _ = EVENTS.set(events);
        let result = unsafe { create() };
        match result {
            Ok((hwnd, icon)) => {
                let _ = ready.send(Ok(hwnd.0 as usize));
                unsafe { pump() };
                let data = icon;
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_DELETE, &data);
                    let _ = DestroyWindow(hwnd);
                }
            }
            Err(e) => {
                let _ = ready.send(Err(e));
            }
        }
    }

    unsafe fn create() -> io::Result<(HWND, NOTIFYICONDATAW)> {
        let instance = GetModuleHandleW(None).map_err(|e| io::Error::other(e.to_string()))?;
        let hinstance = HINSTANCE::from(instance);
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance,
            lpszClassName: w!("AetherTray"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error());
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("AetherTray"),
            w!("AETHER OS"),
            Default::default(),
            0,
            0,
            0,
            0,
            HWND(std::ptr::null_mut()),
            HMENU(std::ptr::null_mut()),
            hinstance,
            None,
        )
        .map_err(|e| io::Error::other(e.to_string()))?;
        let icon = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: CALLBACK,
            hIcon: icon,
            ..Default::default()
        };
        let tip: Vec<u16> = "AETHER OS — Alt+Space to summon"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let count = tip.len().min(data.szTip.len());
        data.szTip[..count].copy_from_slice(&tip[..count]);
        if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
            let _ = DestroyWindow(hwnd);
            return Err(io::Error::other("Shell_NotifyIconW refused the icon"));
        }
        Ok((hwnd, data))
    }

    unsafe fn pump() {
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).into() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            CALLBACK => {
                let mouse = lparam.0 as u32 & 0xFFFF;
                if mouse == WM_RBUTTONUP || mouse == WM_LBUTTONUP {
                    show_menu(hwnd);
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                match wparam.0 & 0xFFFF {
                    ID_SHOW => send(TrayEvent::Show),
                    ID_LOG => open_log(),
                    ID_QUIT => send(TrayEvent::Quit),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }

    fn send(event: TrayEvent) {
        if let Some(events) = EVENTS.get() {
            let _ = events.send(event);
        }
    }

    fn open_log() {
        let Some(path) = LOG_PATH.get() else {
            return;
        };
        let target = path.display().to_string();
        let _ = shell_open(&target);
    }

    unsafe fn show_menu(hwnd: HWND) {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = AppendMenuW(menu, MF_STRING, ID_SHOW, w!("Show AETHER (Alt+Space)"));
        let _ = AppendMenuW(menu, MF_STRING, ID_LOG, w!("Open diagnostics log"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_QUIT, w!("Quit AETHER"));
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, point.x, point.y, 0, hwnd, None);
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
    }
}

#[cfg(not(windows))]
mod imp {
    use super::TrayEvent;
    use std::io;
    use std::path::PathBuf;
    use std::sync::mpsc::Receiver;

    /// The tray only exists on Windows; elsewhere this reports that plainly.
    pub struct Tray;

    impl Tray {
        pub fn spawn(_log_path: PathBuf) -> io::Result<(Tray, Receiver<TrayEvent>)> {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the notification-area icon is Windows-only",
            ))
        }

        pub fn shutdown(&mut self) {}
    }
}

pub use imp::Tray;
