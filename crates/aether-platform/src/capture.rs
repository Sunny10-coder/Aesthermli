//! Windows.Graphics.Capture: the live desktop behind the glass.
//!
//! The launcher paints a real backdrop instead of a procedural one: the monitor
//! under the cursor is captured into a D3D11 texture, copied to a staging texture
//! and handed to the renderer as RGBA rows. AETHER's own window is excluded from
//! capture (`WDA_EXCLUDEFROMCAPTURE`), so the panel never reflects itself.

use std::io;

use windows::core::Interface;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

/// One captured desktop frame, RGBA8, rows top to bottom.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// A capture session bound to one monitor.
pub struct MonitorCapture {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    pool: Direct3D11CaptureFramePool,
    session: windows::Graphics::Capture::GraphicsCaptureSession,
    size: (u32, u32),
}

impl MonitorCapture {
    /// Opens a capture session for the monitor under the mouse pointer.
    pub fn for_monitor_under_cursor() -> io::Result<MonitorCapture> {
        let mut point = Default::default();
        // SAFETY: `point` is a valid POINT for the duration of the call.
        unsafe { GetCursorPos(&mut point) }.map_err(win)?;
        // SAFETY: the point is a plain value; the monitor handle is borrowed implicitly.
        let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
        Self::for_monitor(monitor)
    }

    /// Opens a capture session for one monitor handle.
    pub fn for_monitor(
        monitor: windows::Win32::Graphics::Gdi::HMONITOR,
    ) -> io::Result<MonitorCapture> {
        let (device, context) = create_device()?;
        let winrt_device = direct3d_device(&device)?;

        // SAFETY: GraphicsCaptureItem implements IGraphicsCaptureItemInterop; the
        // monitor handle is valid for the life of the session.
        let interop: IGraphicsCaptureItemInterop =
            windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                .map_err(win)?;
        // SAFETY: the call only reads the monitor handle.
        let item: GraphicsCaptureItem =
            unsafe { interop.CreateForMonitor(monitor) }.map_err(win)?;
        let size = item.Size().map_err(win)?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )
        .map_err(win)?;
        let session = pool.CreateCaptureSession(&item).map_err(win)?;
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);
        session.StartCapture().map_err(win)?;

        Ok(MonitorCapture {
            device,
            context,
            pool,
            session,
            size: (size.Width.max(1) as u32, size.Height.max(1) as u32),
        })
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Takes the next frame if one has arrived. `Ok(None)` means "no new frame",
    /// which is what a compositor with nothing to show returns.
    pub fn grab(&mut self) -> io::Result<Option<FrameImage>> {
        let frame = match self.pool.TryGetNextFrame() {
            Ok(frame) => frame,
            Err(_) => return Ok(None),
        };
        let surface = frame.Surface().map_err(win)?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast().map_err(win)?;
        // SAFETY: the accessor hands back the DXGI interface behind the WinRT
        // surface, as a D3D11 texture with one reference.
        let texture: ID3D11Texture2D = unsafe { access.GetInterface() }.map_err(win)?;

        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `desc` is a valid out-parameter.
        unsafe { texture.GetDesc(&mut desc) };
        let width = desc.Width.max(1);
        let height = desc.Height.max(1);

        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: desc.Format,
            SampleDesc: desc.SampleDesc,
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging: Option<ID3D11Texture2D> = None;
        // SAFETY: the descriptor is well-formed and `staging` receives the texture.
        unsafe {
            self.device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))
        }
        .map_err(win)?;
        let staging = staging.ok_or_else(|| io::Error::other("staging texture was not created"))?;
        // SAFETY: same device, same resource type.
        unsafe { self.context.CopyResource(&staging, &texture) };

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: mapping a staging resource for reading; unmapped below.
        unsafe {
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        }
        .map_err(win)?;

        let row_pitch = mapped.RowPitch as usize;
        let mut rgba = vec![0u8; (width * height * 4) as usize];
        // SAFETY: the mapped buffer holds `RowPitch * height` bytes of BGRA pixels.
        unsafe {
            let source =
                std::slice::from_raw_parts(mapped.pData as *const u8, row_pitch * height as usize);
            for y in 0..height as usize {
                for x in 0..width as usize {
                    let s = y * row_pitch + x * 4;
                    let d = (y * width as usize + x) * 4;
                    rgba[d] = source[s + 2];
                    rgba[d + 1] = source[s + 1];
                    rgba[d + 2] = source[s];
                    rgba[d + 3] = 255;
                }
            }
            self.context.Unmap(&staging, 0);
        }
        let _ = frame.Close();

        Ok(Some(FrameImage {
            width,
            height,
            rgba,
        }))
    }
}

impl Drop for MonitorCapture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn create_device() -> io::Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    let mut level = D3D_FEATURE_LEVEL::default();
    // SAFETY: out-parameters are valid options; no external memory is read.
    unsafe {
        D3D11CreateDevice(
            None,
            windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            Some(&mut level),
            Some(&mut context),
        )
    }
    .map_err(win)?;
    let device = device.ok_or_else(|| io::Error::other("D3D11 device was not created"))?;
    let context = context.ok_or_else(|| io::Error::other("D3D11 context was not created"))?;
    Ok((device, context))
}

fn direct3d_device(device: &ID3D11Device) -> io::Result<IDirect3DDevice> {
    let dxgi: IDXGIDevice = device.cast().map_err(win)?;
    // SAFETY: the DXGI device is alive for the duration of the call.
    let inspectable = unsafe {
        windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice(&dxgi)
    }
    .map_err(win)?;
    inspectable.cast().map_err(win)
}

fn win(error: windows::core::Error) -> io::Error {
    io::Error::other(error.message())
}
