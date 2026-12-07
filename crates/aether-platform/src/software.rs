//! Software presentation, for machines where the GPU surface will not start.
//!
//! The glass material is a GPU shader. When no adapter is available — a virtual
//! machine without a 3D driver, a remote desktop session, a driver reset — the
//! panel used to stay blank. This path paints the composed frame with GDI
//! instead: no blur, no refraction, but the query, the results and the status
//! line are readable and the application is usable.

use std::io;

/// Paints `rgba` (row-major, top-left origin) into `window`'s client area.
#[cfg(windows)]
pub fn present(
    window: &impl raw_window_handle::HasWindowHandle,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> io::Result<()> {
    use raw_window_handle::{RawWindowHandle, Win32WindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        GetDC, ReleaseDC, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        SRCCOPY,
    };
    let needed = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if width == 0 || height == 0 || rgba.len() < needed {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "frame does not match its size",
        ));
    }
    let handle = window
        .window_handle()
        .map_err(|e| io::Error::other(e.to_string()))?
        .as_raw();
    let RawWindowHandle::Win32(Win32WindowHandle { hwnd, .. }) = handle else {
        return Err(io::Error::other("not a Win32 window"));
    };
    let hwnd = HWND(hwnd.get() as *mut core::ffi::c_void);

    // GDI wants BGRA; the compositor produces RGBA. `needed` is a multiple of
    // four, so each chunk is exactly one pixel on every supported toolchain.
    let mut pixels = Vec::with_capacity(needed);
    for pixel in rgba[..needed].chunks(4) {
        pixels.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 0xFF]);
    }

    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    unsafe {
        let dc = GetDC(hwnd);
        if dc.is_invalid() {
            return Err(io::Error::other("no device context"));
        }
        let written = StretchDIBits(
            dc,
            0,
            0,
            width as i32,
            height as i32,
            0,
            0,
            width as i32,
            height as i32,
            Some(pixels.as_ptr() as *const core::ffi::c_void),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        ReleaseDC(hwnd, dc);
        if written == 0 {
            return Err(io::Error::other("StretchDIBits refused the frame"));
        }
    }
    Ok(())
}

/// No software path exists for this platform, so the GPU is required.
#[cfg(not(windows))]
pub fn present(
    _window: &impl raw_window_handle::HasWindowHandle,
    _width: u32,
    _height: u32,
    _rgba: &[u8],
) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "software presentation is implemented for Windows only",
    ))
}
