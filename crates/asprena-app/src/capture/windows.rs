use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use ::windows::core::BOOL;
use ::windows::Win32::Foundation::{HWND, LPARAM, RECT, TRUE};
use ::windows::Win32::Graphics::Direct3D11::*;
use ::windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use ::windows::Win32::Graphics::Dxgi::IDXGIDevice;
use ::windows::Win32::Graphics::Gdi::*;
use ::windows::Win32::System::Threading::{
    GetCurrentProcessId, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use ::windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use ::windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use ::windows::Win32::UI::WindowsAndMessaging::*;
use anyhow::{anyhow, Result};
use windows::core::{factory, Interface, PWSTR};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;

use asprena_core::config::CaptureSource;

use super::CaptureFrame;
use crate::state::{SourceInfo, SourceKind};

pub struct WgcCapture {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    item: GraphicsCaptureItem,
    closed_token: Option<i64>,
    /// Set by the item's Closed event (the window closed, the monitor went away).
    closed: Arc<std::sync::atomic::AtomicBool>,
    /// Size the frame pool was made for; Recreated when the content size changes.
    pool_size: windows::Graphics::SizeInt32,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    destination: Option<ID3D11Texture2D>,
    width: u32,
    height: u32,
    /// The captured window (0 for a monitor).
    window: isize,
    /// Expected process name for `window` (empty for a monitor or hang dialog).
    process: String,
    /// When `window` was last verified to still exist and belong to `process`.
    window_checked: Option<std::time::Instant>,
    /// Windows' "not responding" dialog (end the program or wait) while it stands over the
    /// captured window, captured too and drawn over it.
    hang: Option<HangDialog>,
    /// When the window was last looked at for that dialog.
    hang_checked: Option<std::time::Instant>,
    /// The window's picture with the dialog drawn over it.
    composed: Option<ID3D11Texture2D>,
    /// See `make_room`: how long before a frame is taken. None: no need.
    lead: Option<Duration>,
    /// The frames taken last, not given back to the pool yet: Windows copies nothing into it.
    held: Vec<Direct3D11CaptureFrame>,
    /// `make_room` gave them back since the last poll.
    roomy: bool,
    /// So many polls more hold nothing: one came before there was room, and got no picture.
    wary: u32,
    /// How often `poll` is called.
    fps: u32,
}

/// Windows' dialog for a window that stopped responding, and its capture.
struct HangDialog {
    hwnd: isize,
    capture: Box<Wgc>,
    /// Its newest picture.
    frame: Option<(ID3D11Texture2D, u32, u32)>,
}

/// How often a captured window is looked at for the "not responding" dialog.
const HANG_CHECK: std::time::Duration = std::time::Duration::from_millis(250);
/// How often a captured window is verified to still exist and belong to the same process.
const WINDOW_CHECK: Duration = Duration::from_millis(250);
/// How often a GDI monitor capture rechecks display geometry and connection.
const MONITOR_CHECK: Duration = Duration::from_secs(1);
/// Number of textures kept in each WGC frame pool.
const WGC_POOL_BUFFERS: i32 = 1;

/// A WGC capture, opened on a thread of its own: Windows takes up to several hundred
/// milliseconds for it while a game runs, and all of Asprena would stand still.
pub enum Wgc {
    Opening(std::sync::mpsc::Receiver<Result<WgcCapture>>),
    Open(WgcCapture),
}

impl Wgc {
    pub fn open(source: &CaptureSource, device: Option<&ID3D11Device>, cursor: bool) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let (source, device) = (source.clone(), device.cloned());
        // Without a thread nothing sends, and `get` tells so.
        let _ = std::thread::Builder::new().name("asprena-wgc-open".into()).spawn(move || {
            // When nobody waits any more (the panel closed), it is dropped here, which closes it.
            let _ = tx.send(WgcCapture::new(&source, device.as_ref(), cursor));
        });
        Self::Opening(rx)
    }

    /// The capture; None while it is still opening.
    pub fn get(&mut self) -> Result<Option<&mut WgcCapture>> {
        use std::sync::mpsc::TryRecvError;
        if let Self::Opening(rx) = self {
            match rx.try_recv() {
                Ok(opened) => *self = Self::Open(opened?),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => return Err(anyhow!("the thread that opens WGC ended")),
            }
        }
        Ok(match self {
            Self::Open(w) => Some(w),
            Self::Opening(_) => None,
        })
    }

    /// Held GPU textures and their estimated bytes (for `ASPRENA_PROFILE=1`).
    pub(super) fn gpu_bytes(&self) -> (usize, u64) {
        match self {
            Self::Open(w) => w.gpu_bytes(),
            Self::Opening(_) => (0, 0),
        }
    }
}

impl WgcCapture {
    pub fn new(source: &CaptureSource, device: Option<&ID3D11Device>, cursor: bool) -> Result<Self> {
        let device = device.ok_or_else(|| anyhow!("no D3D11 device"))?.clone();
        let context = unsafe { device.GetImmediateContext() }?;
        unsafe {
            let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = match source {
                CaptureSource::Monitor { index, device } => {
                    let (_, m) = find_monitor(*index, device)?;
                    interop.CreateForMonitor(m.hmon)?
                }
                CaptureSource::Window { hwnd, .. } => {
                    interop.CreateForWindow(HWND(*hwnd as *mut c_void))?
                }
                CaptureSource::TestPattern => return Err(anyhow!("test pattern has no WGC item")),
            };
            let (window, process) = match source {
                CaptureSource::Window { hwnd, process, .. } => (*hwnd as isize, process.clone()),
                _ => (0, String::new()),
            };
            let size = item.Size()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &winrt_device(&device)?,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                WGC_POOL_BUFFERS,
                size,
            )?;
            let session = match pool.CreateCaptureSession(&item) {
                Ok(s) => s,
                Err(e) => {
                    // No WgcCapture is made, so its Drop never closes the pool
                    // (WinRT IClosable is not closed by Release alone).
                    let _ = pool.Close();
                    return Err(e.into());
                }
            };
            let _ = session.SetIsCursorCaptureEnabled(cursor);
            // No yellow capture border (Windows 11; unpackaged apps may drop it).
            if let Err(e) = session.SetIsBorderRequired(false) {
                log::debug!("capture border cannot be hidden: {e}");
            }
            let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let flag = closed.clone();
            // Registering Closed must not fail silently (main): without it a
            // gone window/monitor would never be noticed. But a halfway
            // failure (here, StartCapture, or already closed) still closes
            // session/pool by hand (low fix): Self is
            // never built, so Drop cannot do it, and IClosable is not closed
            // by Release alone.
            let closed_token = match item.Closed(&windows::Foundation::TypedEventHandler::new(
                move |_, _| {
                    flag.store(true, std::sync::atomic::Ordering::SeqCst);
                    Ok(())
                },
            )) {
                Ok(t) => t,
                Err(e) => {
                    let _ = session.Close();
                    let _ = pool.Close();
                    return Err(e.into());
                }
            };
            let started = session.StartCapture();
            if started.is_err() || closed.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = item.RemoveClosed(closed_token);
                let _ = session.Close();
                let _ = pool.Close();
                started?;
                return Err(anyhow!("the captured window or monitor is gone"));
            }
            Ok(Self {
                lead: None,
                held: Vec::new(),
                roomy: false,
                wary: 0,
                fps: 0,
                pool,
                session,
                item,
                closed_token: Some(closed_token),
                closed,
                pool_size: size,
                device,
                context,
                destination: None,
                width: size.Width as u32,
                height: size.Height as u32,
                window,
                process,
                window_checked: None,
                hang: None,
                hang_checked: None,
                composed: None,
            })
        }
    }

    /// Held GPU textures (pool buffers, copy targets, hang dialog) and estimated bytes.
    pub(super) fn gpu_bytes(&self) -> (usize, u64) {
        let mut count = WGC_POOL_BUFFERS as usize;
        let mut bytes = u64::from(self.pool_size.Width.max(0) as u32)
            * u64::from(self.pool_size.Height.max(0) as u32)
            * 4
            * WGC_POOL_BUFFERS as u64;
        if let Some(t) = &self.destination {
            count += 1;
            bytes += crate::render::d3d11::texture_bytes(t);
        }
        if let Some(t) = &self.composed {
            count += 1;
            bytes += crate::render::d3d11::texture_bytes(t);
        }
        if let Some(h) = &self.hang {
            // h.frame is a clone of h.capture's destination, counted in its own
            // gpu_bytes; counting it here too would double it.
            let (hc, hb) = h.capture.gpu_bytes();
            count += hc;
            bytes += hb;
        }
        (count, bytes)
    }

    /// How often `poll` is going to be called.
    pub fn taken(&mut self, fps: u32) {
        if std::mem::replace(&mut self.fps, fps) != fps {
            self.lead = lead(fastest_screen(), fps);
        }
    }

    /// To be called between two polls, with the time `left` to the next one. Windows fills the
    /// pool and then puts nothing new into it, so what is in it gets old. So it stays full after
    /// a poll, and has room again only one or two frames before the next: they are new, and no
    /// others are copied. (What changed in between comes then too, also when nothing changes any
    /// more: measured.)
    pub fn make_room(&mut self, left: Duration) {
        if !self.roomy && self.lead.is_some_and(|l| left <= l) {
            self.roomy = true;
            self.give_back();
        }
    }

    fn give_back(&mut self) {
        for f in self.held.drain(..) {
            let _ = f.Close();
        }
    }

    /// The newest picture, if there is a new one. For a window that stopped responding, Windows'
    /// dialog to end it or wait is drawn over it where it stands on the screen: the window
    /// itself makes no new pictures then, and the dialog is a window of its own.
    pub fn poll(&mut self) -> Result<Option<CaptureFrame>> {
        let fresh = self.poll_frame()?;
        if self.window == 0 {
            return Ok(fresh);
        }
        let had = self.hang.is_some();
        let due = self.hang_checked.map_or(true, |t| t.elapsed() >= HANG_CHECK);
        if due {
            self.hang_checked = Some(std::time::Instant::now());
            self.look_for_hang_dialog();
        }
        let mut changed = fresh.is_some() || had != self.hang.is_some();
        if let Some(d) = &mut self.hang {
            match d.capture.get().and_then(|w| w.map_or(Ok(None), WgcCapture::poll_frame)) {
                Ok(Some(CaptureFrame::Gpu { texture, width, height, .. })) => {
                    d.frame = Some((texture, width, height));
                    changed = true;
                }
                Ok(_) => {}
                Err(e) => {
                    log::debug!("the not-responding dialog cannot be captured: {e}");
                    self.hang = None;
                    self.composed = None;
                    changed = true;
                }
            }
        }
        if !changed {
            return Ok(None);
        }
        match self.compose() {
            Some(frame) => Ok(Some(frame)),
            // No dialog (or nothing of it yet): the window's own picture.
            None => Ok(fresh.or_else(|| {
                self.destination.clone().map(|texture| CaptureFrame::Gpu {
                    changed: None,
                    texture,
                    width: self.width,
                    height: self.height,
                })
            })),
        }
    }

    /// Finds Windows' dialog for the captured window while that does not respond, and lets it
    /// go once it is closed.
    fn look_for_hang_dialog(&mut self) {
        unsafe {
            if let Some(d) = &self.hang {
                let h = HWND(d.hwnd as *mut c_void);
                if IsWindow(Some(h)).as_bool() && IsWindowVisible(h).as_bool() {
                    return;
                }
                self.hang = None;
                self.composed = None;
            }
            let window = HWND(self.window as *mut c_void);
            if !IsHungAppWindow(window).as_bool() {
                return;
            }
            let Some(hwnd) = hang_dialog_over(window) else { return };
            let source = CaptureSource::Window { hwnd: hwnd as u64, title: String::new(), process: String::new() };
            let capture = Box::new(Wgc::open(&source, Some(&self.device), false));
            self.hang = Some(HangDialog { hwnd, capture, frame: None });
        }
    }

    /// The window's picture with the dialog drawn over it, at the place it has over the
    /// window on the screen.
    fn compose(&mut self) -> Option<CaptureFrame> {
        let d = self.hang.as_ref()?;
        let (dialog, dw, dh) = d.frame.clone()?;
        let base = self.destination.clone()?;
        let (w, h) = (self.width, self.height);
        unsafe {
            let wb = frame_bounds(HWND(self.window as *mut c_void))?;
            let db = frame_bounds(HWND(d.hwnd as *mut c_void))?;
            // Screen to picture (the picture is the window's frame bounds; the same scale as a
            // rule, other if the window was scaled by Windows).
            let sx = w as f64 / (wb.right - wb.left).max(1) as f64;
            let sy = h as f64 / (wb.bottom - wb.top).max(1) as f64;
            let x = ((db.left - wb.left) as f64 * sx).round() as i64;
            let y = ((db.top - wb.top) as f64 * sy).round() as i64;
            // The part of the dialog that falls inside the picture.
            let left = (-x).max(0) as u32;
            let top = (-y).max(0) as u32;
            let right = (dw as i64).min(w as i64 - x).max(0) as u32;
            let bottom = (dh as i64).min(h as i64 - y).max(0) as u32;
            if right <= left || bottom <= top {
                return None;
            }
            let fits = |t: &ID3D11Texture2D| {
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                t.GetDesc(&mut desc);
                desc.Width == w && desc.Height == h
            };
            if !self.composed.as_ref().is_some_and(fits) {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: w,
                    Height: h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let mut t = None;
                self.device.CreateTexture2D(&desc, None, Some(&mut t)).ok()?;
                self.composed = t;
            }
            let out = self.composed.clone()?;
            self.context.CopyResource(&out, &base);
            let area = D3D11_BOX { left, top, front: 0, right, bottom, back: 1 };
            self.context.CopySubresourceRegion(
                &out,
                0,
                (x + left as i64) as u32,
                (y + top as i64) as u32,
                0,
                &dialog,
                0,
                Some(&area),
            );
            Some(CaptureFrame::Gpu { texture: out, width: w, height: h, changed: None })
        }
    }

    /// The newest picture of the captured window or monitor alone.
    fn poll_frame(&mut self) -> Result<Option<CaptureFrame>> {
        // Where the app comes by too seldom to make room in time, none is held.
        if !self.held.is_empty() {
            self.wary = 60;
        }
        self.wary = self.wary.saturating_sub(1);
        let hold = std::mem::take(&mut self.roomy) && self.wary == 0;
        self.give_back();
        let frame = self.newest();
        if !hold {
            self.give_back();
        }
        frame
    }

    /// Takes all frames of the pool and copies the newest.
    fn newest(&mut self) -> Result<Option<CaptureFrame>> {
        unsafe {
            if self.closed.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(anyhow!("the captured window or monitor is gone"));
            }
            // Catch a missed Closed event (or a window closed before registration) without
            // opening the process every frame.
            if self.window != 0
                && self.window_checked.is_none_or(|t| t.elapsed() >= WINDOW_CHECK)
            {
                self.window_checked = Some(std::time::Instant::now());
                if !same_window(self.window, &self.process) {
                    return Err(anyhow!("the captured window is gone"));
                }
            }
            loop {
                match self.pool.TryGetNextFrame() {
                    Ok(f) => self.held.push(f),
                    // An empty pool returns S_OK with a null frame, which windows-core turns into HRESULT(0).
                    Err(e) if e.code().0 == 0 => break,
                    Err(e) => return Err(e.into()),
                }
            }
            let Some(frame) = self.held.last().cloned() else {
                return Ok(None);
            };
            let surface = frame.Surface()?;
            let access: IDirect3DDxgiInterfaceAccess = surface.cast()?;
            let texture: ID3D11Texture2D = access.GetInterface()?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            // The window or monitor changed size: the pool keeps its old size
            // until Recreated, and only the content part of the surface is real.
            let content = frame.ContentSize().unwrap_or(self.pool_size);
            if content.Width <= 0 || content.Height <= 0 {
                // Minimized or degenerate content: keep the last good picture.
                return Ok(None);
            }
            if content.Width != self.pool_size.Width || content.Height != self.pool_size.Height {
                if self
                    .pool
                    .Recreate(&winrt_device(&self.device)?, DirectXPixelFormat::B8G8R8A8UIntNormalized, WGC_POOL_BUFFERS, content)
                    .is_ok()
                {
                    self.pool_size = content;
                }
            }
            let w = (content.Width as u32).min(desc.Width);
            let h = (content.Height as u32).min(desc.Height);
            if w == 0 || h == 0 {
                return Ok(None);
            }
            if self.destination.is_none() || self.width != w || self.height != h {
                let ddesc = D3D11_TEXTURE2D_DESC {
                    Width: w,
                    Height: h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let mut dest = None;
                self.device.CreateTexture2D(&ddesc, None, Some(&mut dest))?;
                self.destination = dest;
                self.width = w;
                self.height = h;
            }
            if let Some(dest) = &self.destination {
                let area = D3D11_BOX { left: 0, top: 0, front: 0, right: w, bottom: h, back: 1 };
                self.context.CopySubresourceRegion(dest, 0, 0, 0, 0, &texture, 0, Some(&area));
            }
            let dest = self
                .destination
                .clone()
                .ok_or_else(|| anyhow!("capture destination"))?;
            Ok(Some(CaptureFrame::Gpu {
                texture: dest,
                width: w,
                height: h,
                changed: None,
            }))
        }
    }
}

/// The device as WinRT wants it.
fn winrt_device(device: &ID3D11Device) -> Result<IDirect3DDevice> {
    let dxgi: IDXGIDevice = device.cast()?;
    Ok(unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }?.cast()?)
}

/// Windows' dialog for a window that stopped responding ("end the program or wait"), shown
/// over that window: a dialog box of WerFault.exe whose middle lies on the window.
unsafe fn hang_dialog_over(window: HWND) -> Option<isize> {
    struct Find {
        over: RECT,
        found: Option<isize>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let find = &mut *(lparam.0 as *mut Find);
        if !IsWindowVisible(hwnd).as_bool() {
            return TRUE;
        }
        let mut class = [0u16; 16];
        let n = GetClassNameW(hwnd, &mut class) as usize;
        if String::from_utf16_lossy(&class[..n]) != "#32770" {
            return TRUE;
        }
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() {
            return TRUE;
        }
        let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let o = find.over;
        if cx < o.left || cx >= o.right || cy < o.top || cy >= o.bottom {
            return TRUE;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if process_name(pid).is_some_and(|p| p.eq_ignore_ascii_case("WerFault.exe")) {
            find.found = Some(hwnd.0 as isize);
            return BOOL(0);
        }
        TRUE
    }
    let mut find = Find { over: frame_bounds(window)?, found: None };
    let _ = EnumWindows(Some(each), LPARAM(&mut find as *mut Find as isize));
    find.found
}

/// Where a window is on the screen, without its invisible resize border (what its capture shows).
unsafe fn frame_bounds(hwnd: HWND) -> Option<RECT> {
    use ::windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    let mut r = RECT::default();
    DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut RECT as *mut c_void, size_of::<RECT>() as u32)
        .ok()
        .or_else(|| GetWindowRect(hwnd, &mut r).ok())?;
    Some(r)
}

/// How long before a frame is taken the pool gets room (see `make_room`), for a screen of `hz`
/// of which `fps` pictures a second are taken: time for a new frame, and for the app to come by
/// (it does so 90 times a second). Measured, at 24 a second: the picture is 20 -> 10 ms old at
/// 60 Hz, as old as a duplicate, and the compositor does less. Where that sum reaches the time
/// between two pictures (120 Hz at 60 a second), room would be made right after a poll and the
/// next frame would sit in the pool getting old, so there it is 1/fps - 1/hz instead: still at
/// least one screen frame (hz >= 2 * fps), and less than the time between two pictures.
/// None: the pool does not get full.
fn lead(hz: u32, fps: u32) -> Option<Duration> {
    let hz = if hz > 1 { hz } else { 60 };
    (fps > 0 && hz >= 2 * fps).then(|| {
        let lead = Duration::from_secs_f64(1.0 / f64::from(hz) + 1.0 / 90.0);
        if lead < Duration::from_secs(1) / fps {
            lead
        } else {
            Duration::from_secs_f64(1.0 / f64::from(fps) - 1.0 / f64::from(hz))
        }
    })
}

/// The refresh rate of the fastest screen. For a window on a slower one the lead is too short:
/// then the frame is sometimes as old as without it.
fn fastest_screen() -> u32 {
    let rate = |i| {
        let mut screen = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        unsafe { EnumDisplayDevicesW(None, i, &mut screen, 0) }.as_bool().then(|| {
            let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
            let known = unsafe { EnumDisplaySettingsW(windows::core::PCWSTR(screen.DeviceName.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool();
            if known { mode.dmDisplayFrequency } else { 0 }
        })
    };
    (0..).map_while(rate).max().unwrap_or(0)
}

impl Drop for WgcCapture {
    fn drop(&mut self) {
        self.give_back();
        // Stop the capture now (and its border, where Windows draws one), not
        // whenever the last reference goes away.
        if let Some(t) = self.closed_token.take() {
            let _ = self.item.RemoveClosed(t);
        }
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

pub struct GdiCapture {
    source: CaptureSource,
    width: u32,
    height: u32,
    monitor_origin: (i32, i32),
    /// When a WGC-fallback session should try WGC again (None when GDI was chosen directly).
    retry_wgc_at: Option<std::time::Instant>,
    /// When the target window or monitor was last rechecked.
    checked: Option<std::time::Instant>,
    /// Target is minimized or has a degenerate rect: keep the last picture until restored.
    paused: bool,
    /// A memory DC and a bitmap of the capture size, made on the first poll and kept (not
    /// made again every frame).
    mem: Option<(HDC, HBITMAP)>,
    /// Pixel buffers handed out: one no longer held elsewhere (the panel keeps the newest)
    /// is filled again instead of a new one.
    buffers: Vec<Arc<Vec<u8>>>,
}

impl GdiCapture {
    pub fn new(source: &CaptureSource, retry_wgc_after: Option<Duration>) -> Result<Self> {
        let (width, height, monitor_origin) = match source {
            CaptureSource::Monitor { index, device } => {
                let (_, m) = find_monitor(*index, device)?;
                let rect = &m.rect;
                ((rect.right - rect.left) as u32, (rect.bottom - rect.top) as u32, (rect.left, rect.top))
            }
            CaptureSource::Window { hwnd, .. } => {
                let h = HWND(*hwnd as *mut c_void);
                let mut rect = RECT::default();
                unsafe {
                    GetWindowRect(h, &mut rect)?;
                }
                ((rect.right - rect.left).max(1) as u32, (rect.bottom - rect.top).max(1) as u32, (rect.left, rect.top))
            }
            CaptureSource::TestPattern => return Err(anyhow!("test pattern has no GDI source")),
        };
        let retry_wgc_at = retry_wgc_after.and_then(|d| std::time::Instant::now().checked_add(d));
        Ok(Self {
            source: source.clone(),
            width,
            height,
            monitor_origin,
            retry_wgc_at,
            checked: None,
            paused: false,
            mem: None,
            buffers: Vec::new(),
        })
    }

    /// Whether this fallback session is due to try WGC again.
    pub fn wgc_retry_due(&self) -> bool {
        self.retry_wgc_at.is_some_and(|at| std::time::Instant::now() >= at)
    }

    fn drop_mem(&mut self) {
        if let Some((mem, bmp)) = self.mem.take() {
            unsafe {
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(mem);
            }
        }
    }

    fn adopt_geometry(&mut self, width: u32, height: u32, origin: (i32, i32)) {
        // Only a size change needs a new bitmap; a move alone keeps the DC and bitmap.
        if self.width != width || self.height != height {
            self.drop_mem();
        }
        (self.width, self.height, self.monitor_origin) = (width, height, origin);
    }

    /// Periodically verifies that the target still exists and updates its rectangle.
    fn check_target(&mut self) -> Result<()> {
        let interval = match self.source {
            CaptureSource::Window { .. } => WINDOW_CHECK,
            CaptureSource::Monitor { .. } => MONITOR_CHECK,
            CaptureSource::TestPattern => return Ok(()),
        };
        if !self.checked.is_none_or(|t| t.elapsed() >= interval) {
            return Ok(());
        }
        self.checked = Some(std::time::Instant::now());
        let next = match &self.source {
            CaptureSource::Window { hwnd, process, .. } => {
                let h = HWND(*hwnd as isize as *mut c_void);
                if !same_window(*hwnd as isize, process) {
                    return Err(anyhow!("the captured window is gone"));
                }
                if unsafe { IsIconic(h) }.as_bool() {
                    None
                } else {
                    let mut rect = RECT::default();
                    unsafe { GetWindowRect(h, &mut rect) }?;
                    let (w, h_px) = (rect.right - rect.left, rect.bottom - rect.top);
                    (w > 0 && h_px > 0).then_some((w as u32, h_px as u32, (rect.left, rect.top)))
                }
            }
            CaptureSource::Monitor { index, device } => {
                let (_, m) = find_monitor(*index, device)?;
                let (w, h_px) = (m.rect.right - m.rect.left, m.rect.bottom - m.rect.top);
                (w > 0 && h_px > 0).then_some((w as u32, h_px as u32, (m.rect.left, m.rect.top)))
            }
            CaptureSource::TestPattern => return Ok(()),
        };
        match next {
            Some((w, h, origin)) => {
                self.paused = false;
                self.adopt_geometry(w, h, origin);
            }
            None => self.paused = true,
        }
        Ok(())
    }

    pub fn poll(&mut self) -> Result<Option<CaptureFrame>> {
        self.check_target()?;
        if self.paused {
            return Ok(None);
        }
        let size = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|n| n.checked_mul(4))
            .filter(|&n| n > 0 && n <= 512 * 1024 * 1024)
            .ok_or_else(|| anyhow!("capture size {}x{} is not usable", self.width, self.height))?;
        unsafe {
            let screen = GetDC(None);
            if screen.is_invalid() {
                return Err(anyhow!("GetDC failed"));
            }
            if self.mem.is_none() {
                let mem = CreateCompatibleDC(Some(screen));
                if mem.is_invalid() {
                    ReleaseDC(None, screen);
                    return Err(anyhow!("CreateCompatibleDC failed"));
                }
                let bmp = CreateCompatibleBitmap(screen, self.width as i32, self.height as i32);
                if bmp.is_invalid() {
                    let _ = DeleteDC(mem);
                    ReleaseDC(None, screen);
                    return Err(anyhow!("CreateCompatibleBitmap failed"));
                }
                self.mem = Some((mem, bmp));
            }
            let (mem, bmp) = self.mem.unwrap();
            let old = SelectObject(mem, bmp.into());
            let ok = BitBlt(
                mem,
                0,
                0,
                self.width as i32,
                self.height as i32,
                Some(screen),
                self.monitor_origin.0,
                self.monitor_origin.1,
                SRCCOPY,
            );
            // GetDIBits must not read a bitmap that is selected into a DC.
            let _ = SelectObject(mem, old);
            ReleaseDC(None, screen);
            ok.map_err(|e| anyhow!("BitBlt failed: {e}"))?;
            let mut pixels = match self.buffers.iter().position(|b| Arc::strong_count(b) == 1) {
                Some(i) => self.buffers.swap_remove(i),
                None => Arc::new(vec![0u8; size]),
            };
            let buf = Arc::get_mut(&mut pixels).expect("a buffer held nowhere else");
            buf.resize(size, 0);
            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = self.width as i32;
            info.bmiHeader.biHeight = -(self.height as i32);
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB.0;
            if GetDIBits(mem, bmp, 0, self.height, Some(buf.as_mut_ptr() as *mut c_void), &mut info, DIB_RGB_COLORS) == 0 {
                return Err(anyhow!("GetDIBits failed"));
            }
            // Two kept: the panel holds the newest, the other is free for the next frame.
            if self.buffers.len() < 2 {
                self.buffers.push(pixels.clone());
            }
            Ok(Some(CaptureFrame::Cpu {
                width: self.width,
                height: self.height,
                pixels,
                bgra: true,
            }))
        }
    }
}

impl Drop for GdiCapture {
    fn drop(&mut self) {
        self.drop_mem();
    }
}

/// Monitors and windows that can become panels. Minimized windows and
/// Asprena's own windows are listed only when asked for.
pub fn enumerate_sources(include_minimized: bool, include_own: bool) -> Vec<SourceInfo> {
    let mut out = Vec::new();
    if let Ok(monitors) = enumerate_monitors() {
        for (i, Mon { rect, primary, device, .. }) in monitors.iter().enumerate() {
            out.push(SourceInfo {
                kind: SourceKind::Monitor,
                title: if *primary {
                    "Primary Monitor".to_string()
                } else {
                    format!("Display {}", i + 1)
                },
                detail: format!(
                    "Display {} · {}×{}",
                    i + 1,
                    rect.right - rect.left,
                    rect.bottom - rect.top
                ),
                width: (rect.right - rect.left).max(0) as u32,
                height: (rect.bottom - rect.top).max(0) as u32,
                primary: *primary,
                hwnd: 0,
                monitor_index: i as u32,
                monitor_device: device.clone(),
                process: String::new(),
            });
        }
    }
    unsafe {
        let mut find = WindowFind {
            list: Vec::new(),
            include_minimized,
            include_own,
        };
        let ptr = &mut find as *mut WindowFind as isize;
        let _ = EnumWindows(Some(enum_window), LPARAM(ptr));
        out.extend(find.list);
    }
    out
}

struct WindowFind {
    list: Vec<SourceInfo>,
    include_minimized: bool,
    include_own: bool,
}

/// The window that a closed one's program opened in its place, or None when there is none or
/// more than one could be it: no picture is better than another window's. `taken` are the
/// windows of other panels.
pub fn window_again(source: &CaptureSource, taken: &[u64]) -> Option<u64> {
    let CaptureSource::Window { hwnd, title, process } = source else { return None };
    if process.is_empty() {
        return None;
    }
    let seen = SEEN_WINDOWS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|s| s.get(&(*hwnd as isize)).copied());
    // These show other programs' windows: only the title tells whose.
    let hosts = ["explorer", "ApplicationFrameHost"].iter().any(|h| same_process(h, process));
    let found: Vec<(u64, String, bool)> = enumerate_sources(true, false)
        .into_iter()
        .filter(|s| s.kind == SourceKind::Window && same_process(process, &s.process) && !taken.contains(&s.hwnd))
        .map(|s| {
            let restarted = !hosts && seen.is_none_or(|t| started(s.hwnd).is_some_and(|at| at > t));
            (s.hwnd, s.title, restarted)
        })
        .collect();
    the_same(&found, title)
}

/// Of a program's windows (handle, title, whether the program started after the closed window
/// was last seen): the only one of that title, or else the only one of a program that was
/// started again (titles change, as with the page or the chat that is open).
fn the_same(windows: &[(u64, String, bool)], title: &str) -> Option<u64> {
    let only = |fits: &dyn Fn(&(u64, String, bool)) -> bool| {
        let mut w = windows.iter().filter(|w| fits(w));
        w.next().filter(|_| w.next().is_none()).map(|w| w.0)
    };
    match windows.iter().any(|w| w.1 == title) {
        true => only(&|w| w.1 == title),
        false => only(&|w| w.2),
    }
}

/// When the program of this window started.
fn started(hwnd: u64) -> Option<SystemTime> {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(HWND(hwnd as isize as *mut c_void), Some(&mut pid));
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let [mut start, mut exit, mut kernel, mut user] = [Default::default(); 4];
        let r = GetProcessTimes(handle, &mut start, &mut exit, &mut kernel, &mut user);
        let _ = ::windows::Win32::Foundation::CloseHandle(handle);
        r.ok()?;
        // Counted in 100 ns since 1601.
        let t = (start.dwHighDateTime as u64) << 32 | start.dwLowDateTime as u64;
        let since_1970 = t.checked_sub(116_444_736_000_000_000)?;
        Some(SystemTime::UNIX_EPOCH + Duration::from_micros(since_1970 / 10))
    }
}

unsafe extern "system" fn enum_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let find = &mut *(lparam.0 as *mut WindowFind);
    if !IsWindowVisible(hwnd).as_bool() {
        return TRUE;
    }
    let minimized = IsIconic(hwnd).as_bool();
    if minimized && !find.include_minimized {
        return TRUE;
    }
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return TRUE;
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let n = GetWindowTextW(hwnd, &mut buf);
    if n <= 0 {
        return TRUE;
    }
    let title = String::from_utf16_lossy(&buf[..n as usize]);
    if title.is_empty() {
        return TRUE;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == GetCurrentProcessId() && !find.include_own {
        return TRUE;
    }
    let mut rect = RECT::default();
    if minimized {
        // A minimized window sits off screen at icon size; use the size it
        // has when restored.
        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if GetWindowPlacement(hwnd, &mut wp).is_err() {
            return TRUE;
        }
        rect = wp.rcNormalPosition;
    } else if GetWindowRect(hwnd, &mut rect).is_err() {
        return TRUE;
    }
    if rect.right - rect.left < 64 || rect.bottom - rect.top < 64 {
        return TRUE;
    }
    let process = process_name(pid).unwrap_or_default();
    let lower = title.to_ascii_lowercase();
    if lower.contains("program manager") || lower.contains("windows input experience") {
        return TRUE;
    }
    find.list.push(SourceInfo {
        kind: SourceKind::Window,
        title,
        detail: process.clone(),
        width: (rect.right - rect.left) as u32,
        height: (rect.bottom - rect.top) as u32,
        primary: false,
        hwnd: hwnd.0 as u64,
        monitor_index: 0,
        monitor_device: String::new(),
        process,
    });
    TRUE
}

/// Whether `actual` names the same executable as `expected` (case-insensitive, ignoring a
/// trailing `.exe` on either side). An empty `expected` means no process was recorded and
/// matches anything.
fn same_process(expected: &str, actual: &str) -> bool {
    if expected.is_empty() {
        return true;
    }
    if actual.is_empty() {
        return false;
    }
    fn stem(s: &str) -> &str {
        let b = s.as_bytes();
        if b.len() >= 4 && b[b.len() - 4..].eq_ignore_ascii_case(b".exe") {
            &s[..s.len() - 4]
        } else {
            s
        }
    }
    stem(expected).eq_ignore_ascii_case(stem(actual))
}

/// Windows whose process name was checked: the process then, and the name asked for. A
/// program may rename its running exe to update itself (Chrome does), and Windows then
/// gives the new name; the process stays the same, so the window does too.
static KNOWN_WINDOWS: Mutex<Option<HashMap<isize, (u32, String)>>> = Mutex::new(None);

/// When each window was last found open (see `window_again`).
static SEEN_WINDOWS: Mutex<Option<HashMap<isize, SystemTime>>> = Mutex::new(None);

/// Whether `hwnd` still refers to a live window owned by `process` (or any live window when
/// `process` is empty).
fn same_window(hwnd: isize, process: &str) -> bool {
    let same = is_window_of(hwnd, process);
    if same {
        let mut seen = SEEN_WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
        seen.get_or_insert_with(HashMap::new).insert(hwnd, SystemTime::now());
    }
    same
}

fn is_window_of(hwnd: isize, process: &str) -> bool {
    let mut known = KNOWN_WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
    let known = known.get_or_insert_with(HashMap::new);
    unsafe {
        let h = HWND(hwnd as *mut c_void);
        if !IsWindow(Some(h)).as_bool() {
            known.remove(&hwnd);
            return false;
        }
        if process.is_empty() {
            return true;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if known.get(&hwnd).is_some_and(|(p, name)| *p == pid && name == process) {
            return true;
        }
        // A name that cannot be read (a protected process) proves nothing:
        // only a readable name that differs shows the handle was reused.
        let same = process_name(pid).is_none_or(|actual| same_process(process, &actual));
        if same {
            known.insert(hwnd, (pid, process.to_string()));
        }
        same
    }
}

/// The source is a window that no longer exists or whose handle was reused by another process.
pub fn window_gone(source: &CaptureSource) -> bool {
    match source {
        CaptureSource::Window { hwnd, process, .. } => !same_window(*hwnd as isize, process),
        _ => false,
    }
}

/// A window of this process that a plugin made (its own page, drawn for a panel): its title,
/// or None for another process's window or one that is gone.
pub fn own_window_title(hwnd: u64) -> Option<String> {
    unsafe {
        let hwnd = HWND(hwnd as isize as *mut _);
        if !IsWindow(Some(hwnd)).as_bool() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != GetCurrentProcessId() {
            return None;
        }
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
        Some(String::from_utf16_lossy(&buf[..n]))
    }
}

pub(crate) fn process_name(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = ::windows::Win32::Foundation::CloseHandle(handle);
        if r.is_err() {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        Some(path.rsplit(['\\', '/']).next().unwrap_or(&path).to_string())
    }
}

#[allow(clippy::type_complexity)]
/// Monitors in the order panels number them: (left, top, width, height, primary).
pub fn monitor_rects() -> Vec<(i32, i32, u32, u32, bool)> {
    enumerate_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| { let r = m.rect; (r.left, r.top, (r.right - r.left).max(0) as u32, (r.bottom - r.top).max(0) as u32, m.primary) })
        .collect()
}

/// A display as Windows lists it now.
pub(super) struct Mon {
    pub(super) hmon: HMONITOR,
    rect: RECT,
    primary: bool,
    /// The display's device path (make, model and port), or its output name when that
    /// can't be read (see `CaptureSource::Monitor`).
    device: String,
}

fn enumerate_monitors() -> Result<Vec<Mon>> {
    unsafe extern "system" fn cb(hmon: HMONITOR, _hdc: HDC, _rect: *mut RECT, data: LPARAM) -> BOOL {
        let list = &mut *(data.0 as *mut Vec<Mon>);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, &mut info.monitorInfo).as_bool() {
            let primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
            let output = wide_str(&info.szDevice);
            // The active screen on that output (EDD_GET_DEVICE_INTERFACE_NAME = 1):
            // entry 0 can be a stale inactive monitor (a dock, MST, a virtual
            // display), whose device path would never match again. With no active
            // entry, the first one stands, as before.
            let mut device = None;
            for i in 0..64 {
                let mut dd = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
                if !EnumDisplayDevicesW(windows::core::PCWSTR(info.szDevice.as_ptr()), i, &mut dd, 1).as_bool() {
                    break;
                }
                let id = wide_str(&dd.DeviceID);
                if id.is_empty() {
                    continue;
                }
                if dd.StateFlags.contains(DISPLAY_DEVICE_ACTIVE) {
                    device = Some(id);
                    break;
                }
                if device.is_none() {
                    device = Some(id);
                }
            }
            list.push(Mon { hmon, rect: info.monitorInfo.rcMonitor, primary, device: device.unwrap_or(output) });
        }
        TRUE
    }
    let mut list: Vec<Mon> = Vec::new();
    let ptr = &mut list as *mut _ as isize;
    let ok = unsafe { EnumDisplayMonitors(None, None, Some(cb), LPARAM(ptr)) };
    if !ok.as_bool() {
        return Err(anyhow!("EnumDisplayMonitors failed"));
    }
    Ok(list)
}

fn wide_str(w: &[u16]) -> String {
    let n = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..n])
}

/// The display a `CaptureSource::Monitor` means: by its device when it has one (None
/// when that display is not connected now), else by its place in the list.
pub(super) fn find_monitor(index: u32, device: &str) -> Result<(usize, Mon)> {
    let list = enumerate_monitors()?;
    let at = if device.is_empty() {
        (index as usize) < list.len()
    } else {
        list.iter().any(|m| m.device == device)
    };
    if !at {
        return Err(anyhow!("display {} is not connected", index + 1));
    }
    let i = if device.is_empty() { index as usize } else { list.iter().position(|m| m.device == device).unwrap_or(0) };
    Ok((i, list.into_iter().nth(i).expect("checked")))
}

/// Displays' device paths, in Windows' order.
pub fn monitor_devices() -> Vec<String> {
    enumerate_monitors().unwrap_or_default().into_iter().map(|m| m.device).collect()
}

/// The screen rectangle (left, top, width, height) of a `CaptureSource::Monitor`.
pub fn monitor_rect(index: u32, device: &str) -> Option<(i32, i32, i32, i32)> {
    let (_, m) = find_monitor(index, device).ok()?;
    let r = m.rect;
    Some((r.left, r.top, r.right - r.left, r.bottom - r.top))
}


/// The index and device path of the display at `rect` (left, top, width, height).
pub fn monitor_at_rect(rect: [i32; 4]) -> Option<(u32, String)> {
    enumerate_monitors()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .find(|(_, m)| {
            let r = m.rect;
            r.left == rect[0]
                && r.top == rect[1]
                && (r.right - r.left).max(0) == rect[2]
                && (r.bottom - r.top).max(0) == rect[3]
        })
        .map(|(i, m)| (i as u32, m.device))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_is_made_where_the_pool_gets_full() {
        for (hz, fps) in [(60, 60), (60, 31), (240, 0)] {
            assert_eq!(lead(hz, fps), None, "{hz} {fps}");
        }
        // Less than the time between two frames, so it is made after one was taken.
        for (hz, fps) in [(60, 24), (60, 30), (0, 24), (144, 30), (240, 24), (120, 60), (144, 60), (240, 90)] {
            assert!(lead(hz, fps).is_some_and(|l| l < Duration::from_secs(1) / fps), "{hz} {fps}");
        }
    }

    /// Frames are held after a poll, but only where room is made for the next.
    #[test]
    fn frames_are_held_until_room_is_made() {
        let _turn = super::super::SCREEN.lock().unwrap_or_else(|e| e.into_inner());
        let device = super::super::tests::device();
        let mut w = WgcCapture::new(&CaptureSource::Monitor { index: 0, device: String::new() }, device.as_ref(), false).unwrap();
        w.lead = Some(Duration::from_millis(20));
        std::thread::sleep(Duration::from_millis(200));
        w.make_room(Duration::from_millis(21));
        assert!(!w.roomy);
        w.make_room(Duration::from_millis(20));
        assert!(w.poll().unwrap().is_some(), "the first picture comes at once");
        assert!(!w.roomy && !w.held.is_empty());
        w.make_room(Duration::from_millis(21));
        assert!(!w.held.is_empty());
        // A poll without room: from then on nothing is held for a while.
        w.poll().unwrap();
        assert!(w.held.is_empty() && w.wary > 0);
        w.make_room(Duration::from_millis(20));
        assert!(w.roomy);
        w.poll().unwrap();
        assert!(w.held.is_empty());
    }

    /// GDI keeps its DC and bitmap, and fills a buffer again once nothing else holds it.
    #[test]
    fn gdi_reuses_its_buffers() {
        let mut g = GdiCapture::new(&CaptureSource::Monitor { index: 0, device: String::new() }, None).unwrap();
        let ptr = |f: &CaptureFrame| match f {
            CaptureFrame::Cpu { width, height, pixels, bgra } => {
                assert_eq!(pixels.len(), *width as usize * *height as usize * 4);
                assert!(*bgra);
                pixels.as_ptr()
            }
            _ => panic!("not a CPU frame"),
        };
        let first = g.poll().unwrap().unwrap();
        let a = ptr(&first);
        // Still held (as by the panel): a second buffer.
        let second = g.poll().unwrap().unwrap();
        let b = ptr(&second);
        assert_ne!(b, a);
        // The panel now holds the second: the first is filled again.
        drop(first);
        let third = g.poll().unwrap().unwrap();
        assert_eq!(ptr(&third), a);
        assert!(g.mem.is_some());
    }

    /// A program that renames its running exe keeps its windows; a name never seen is refused.
    #[test]
    fn a_window_stays_the_same_when_its_exe_is_renamed() {
        unsafe {
            let h = CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::w!("STATIC"), windows::core::w!("asprena test"), WS_POPUP, 0, 0, 10, 10, None, None, None, None).unwrap();
            let hwnd = h.0 as isize;
            let own = process_name(GetCurrentProcessId()).unwrap();
            assert!(!same_window(hwnd, "other.exe"));
            assert!(same_window(hwnd, &own));
            // As after the rename: the name asked for is no longer the one Windows gives.
            let pid = GetCurrentProcessId();
            KNOWN_WINDOWS.lock().unwrap().as_mut().unwrap().insert(hwnd, (pid, "before.exe".into()));
            assert!(same_window(hwnd, "before.exe"));
            // Another process has the handle now.
            KNOWN_WINDOWS.lock().unwrap().as_mut().unwrap().insert(hwnd, (pid + 1, "before.exe".into()));
            assert!(!same_window(hwnd, "before.exe"));
            DestroyWindow(h).unwrap();
            assert!(!same_window(hwnd, &own));
        }
    }

    #[test]
    fn a_window_is_found_again_only_when_it_is_surely_the_same() {
        let w = |hwnd, title: &str, restarted| (hwnd, title.to_string(), restarted);
        // Started again, with the same or another title.
        assert_eq!(the_same(&[w(1, "Friends", true)], "Friends"), Some(1));
        assert_eq!(the_same(&[w(1, "#general", true)], "Friends"), Some(1));
        assert_eq!(the_same(&[w(1, "#general", true), w(2, "Friends", true)], "Friends"), Some(2));
        // The program kept running: its other window is not taken for the closed one …
        assert_eq!(the_same(&[w(1, "Another page", false)], "A page"), None);
        // … but one of the same title is.
        assert_eq!(the_same(&[w(1, "Another page", false), w(2, "A page", false)], "A page"), Some(2));
        // Which one?
        assert_eq!(the_same(&[w(1, "a", true), w(2, "b", true)], "c"), None);
        assert_eq!(the_same(&[w(1, "a", true), w(2, "a", true)], "a"), None);
        assert_eq!(the_same(&[], "a"), None);
    }

    #[test]
    fn same_process_matches_case_insensitively_and_ignores_exe() {
        assert!(same_process("app.exe", "app.exe"));
        assert!(same_process("App.EXE", "app.exe"));
        assert!(same_process("Asprena", "asprena.exe"));
        assert!(same_process("asprena.exe", "Asprena"));
        assert!(!same_process("app.exe", "other.exe"));
        assert!(!same_process("app.exe", ""));
        assert!(same_process("", "anything.exe"));
        assert!(same_process("", ""));
    }
}
