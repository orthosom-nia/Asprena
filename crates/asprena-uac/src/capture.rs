//! Desktop Duplication of one monitor into a shared memory section.
//!
//! Nothing here exists while no prompt is up: the worker thread makes the
//! D3D device when a prompt appears (about 150 ms) and drops it, with the
//! duplication and the section, when the prompt is gone.

use std::sync::atomic::{fence, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use asprena_core::uac::{section_name, Header};
use windows::core::{Interface, HSTRING};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HMODULE, INVALID_HANDLE_VALUE, LUID, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270,
    DXGI_MODE_ROTATION_ROTATE90, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};

use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, SRCCOPY,
};
use windows::Win32::Foundation::HWND;

use crate::log::info;
use crate::sec::{self, Sa};

/// The shortest time between two pictures written to the section (30 a second).
const MIN_GAP: Duration = Duration::from_millis(33);

struct Gpu {
    luid: LUID,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
}

/// D3D devices by adapter, kept for one prompt.
#[derive(Default)]
pub struct Devices {
    list: Vec<Gpu>,
}

fn same_luid(a: LUID, b: LUID) -> bool {
    a.LowPart == b.LowPart && a.HighPart == b.HighPart
}

pub fn rect_eq(a: &RECT, b: &RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}

fn removed(e: &windows::core::Error) -> bool {
    e.code() == DXGI_ERROR_DEVICE_REMOVED || e.code() == DXGI_ERROR_DEVICE_RESET
}

impl Devices {
    fn device_for(&mut self, adapter: &IDXGIAdapter1) -> windows::core::Result<&Gpu> {
        let luid = unsafe { adapter.GetDesc1()? }.AdapterLuid;
        if let Some(i) = self.list.iter().position(|g| same_luid(g.luid, luid)) {
            return Ok(&self.list[i]);
        }
        let t = Instant::now();
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        info!("device ready in {} ms", t.elapsed().as_millis());
        self.list.push(Gpu { luid, device: device.unwrap(), context: context.unwrap() });
        Ok(self.list.last().unwrap())
    }

    /// Makes the device for the monitor `want` (None: the primary one) ahead of [`Capture::start`]:
    /// it takes about 0.2 s. Reads no picture. A failure shows again, and is logged, at the start.
    pub fn prepare(&mut self, want: Option<&RECT>) {
        if let Ok((adapter, ..)) = find_output(want) {
            let _ = self.device_for(&adapter);
        }
    }
}

/// The output whose desktop rect is `want`, or (with None) the primary one
/// (at 0,0; the first one if none is there).
fn find_output(want: Option<&RECT>) -> windows::core::Result<(IDXGIAdapter1, IDXGIOutput1, DXGI_OUTPUT_DESC)> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut first: Option<(IDXGIAdapter1, IDXGIOutput, DXGI_OUTPUT_DESC)> = None;
        let mut i = 0;
        while let Ok(adapter) = factory.EnumAdapters1(i) {
            let mut j = 0;
            while let Ok(out) = adapter.EnumOutputs(j) {
                let d = out.GetDesc()?;
                let r = d.DesktopCoordinates;
                if d.AttachedToDesktop.as_bool() {
                    let hit = match want {
                        Some(w) => rect_eq(&r, w),
                        None => r.left == 0 && r.top == 0,
                    };
                    if hit {
                        return Ok((adapter.clone(), out.cast()?, d));
                    }
                    if first.is_none() {
                        first = Some((adapter.clone(), out, d));
                    }
                }
                j += 1;
            }
            i += 1;
        }
        match (want, first) {
            (None, Some((a, o, d))) => Ok((a, o.cast()?, d)),
            _ => Err(windows::core::Error::from(DXGI_ERROR_NOT_FOUND)),
        }
    }
}

/// Shared memory Asprena reads the pictures from: a named section in this
/// session that only SYSTEM (full) and administrators (read) may open, and
/// that SYSTEM owns. The reader is the elevated Asprena (the helper refuses
/// any other client; see helper.rs), whose token has the administrators
/// group enabled; the same user's non-elevated processes hold that group
/// deny-only, so they cannot read the secure desktop's picture. Granting
/// the user's own SID instead would let any of those processes open it.
struct Section {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    size: u64,
    id: u64,
}

impl Section {
    fn new(size: u64, session: u32) -> windows::core::Result<Self> {
        // The pipe's rule (helper.rs PIPE_SDDL), read-only: SYSTEM full,
        // administrators read.
        let sa = Sa::new("O:SYG:SYD:P(A;;GA;;;SY)(A;;GR;;;BA)")?;
        let id = sec::random_id().ok_or_else(windows::core::Error::from_win32)?;
        unsafe {
            let handle = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                Some(&sa.sa),
                PAGE_READWRITE,
                (size >> 32) as u32,
                size as u32,
                &HSTRING::from(section_name(session, id)),
            )?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                // Someone made this name first: never use theirs.
                let _ = CloseHandle(handle);
                return Err(windows::core::Error::from(ERROR_ALREADY_EXISTS.to_hresult()));
            }
            let view = MapViewOfFile(handle, FILE_MAP_WRITE, 0, 0, size as usize);
            if view.Value.is_null() {
                let e = windows::core::Error::from_win32();
                let _ = CloseHandle(handle);
                return Err(e);
            }
            Ok(Self { handle, view, size, id })
        }
    }

    fn base(&self) -> *mut u8 {
        self.view.Value as *mut u8
    }

    fn seq(&self) -> &AtomicU64 {
        unsafe { &*(self.base().add(Header::SEQ) as *const AtomicU64) }
    }
}

impl Drop for Section {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.handle);
        }
    }
}

/// The capture has to be made again (the caller drops it and starts a new one).
#[derive(Debug)]
pub struct Lost {
    /// The GPU device is gone too: make new devices.
    pub device: bool,
}

/// Captures one monitor while a prompt is up.
pub struct Capture {
    pub rect: RECT,
    output: IDXGIOutput1,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    dup: Option<IDXGIOutputDuplication>,
    rotation: DXGI_MODE_ROTATION,
    /// Size of the pictures DDA gives (before rotation).
    src: (u32, u32),
    /// The newest picture on the GPU, and whether it is newer than the section's.
    latest: ID3D11Texture2D,
    dirty: bool,
    staging: ID3D11Texture2D,
    section: Section,
    seq: u64,
    last_write: Option<Instant>,
    /// Frames and errors, for the log.
    pub stats: (u32, u32),
    /// Asprena hides the mouse cursor in its panels. On the secure desktop
    /// Windows draws the cursor into the duplicated picture, so the picture
    /// written to the section is then read with GDI, which leaves the cursor
    /// out (Desktop Duplication still says when the screen changed).
    pub hide_cursor: bool,
    gdi: Option<Gdi>,
    /// GDI could not be used: the duplicated picture (with the cursor) is used.
    gdi_failed: bool,
}

/// A memory DC with a top-down 32-bit picture of the monitor, for GDI reads.
struct Gdi {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *const u8,
}

impl Gdi {
    fn new(w: i32, h: i32) -> Option<Self> {
        unsafe {
            let dc = CreateCompatibleDC(HDC::default());
            if dc.is_invalid() {
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0) {
                Ok(b) if !bits.is_null() => b,
                Ok(b) => {
                    let _ = DeleteObject(b);
                    let _ = DeleteDC(dc);
                    return None;
                }
                Err(_) => {
                    let _ = DeleteDC(dc);
                    return None;
                }
            };
            let old = SelectObject(dc, bitmap);
            Some(Self { dc, bitmap, old, bits: bits as *const u8 })
        }
    }

    /// Reads the screen at (x, y), w x h, into the picture.
    fn read(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        unsafe {
            let screen = GetDC(HWND::default());
            if screen.is_invalid() {
                return false;
            }
            let ok = BitBlt(self.dc, 0, 0, w, h, screen, x, y, SRCCOPY).is_ok();
            ReleaseDC(HWND::default(), screen);
            let _ = GdiFlush();
            ok
        }
    }
}

impl Drop for Gdi {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.dc);
        }
    }
}

fn texture(device: &ID3D11Device, w: u32, h: u32, staging: bool) -> windows::core::Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: if staging { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
        BindFlags: 0,
        CPUAccessFlags: if staging { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
        MiscFlags: 0,
    };
    let mut t = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut t))? };
    Ok(t.unwrap())
}

fn turned(r: DXGI_MODE_ROTATION) -> bool {
    r == DXGI_MODE_ROTATION_ROTATE90 || r == DXGI_MODE_ROTATION_ROTATE270
}

impl Capture {
    /// Starts capturing the monitor at `want` (or the primary one). The
    /// calling thread must already be on the input desktop. The section is
    /// readable by administrators only (see [`Section`]).
    pub fn start(
        devices: &mut Devices,
        want: Option<&RECT>,
        session: u32,
    ) -> Result<Self, (windows::core::Error, Lost)> {
        let lost = |device| move |e| (e, Lost { device });
        let (adapter, output, desc) = find_output(want).or_else(|_| find_output(None)).map_err(lost(false))?;
        let gpu = devices.device_for(&adapter).map_err(lost(true))?;
        let (device, context) = (gpu.device.clone(), gpu.context.clone());
        let rect = desc.DesktopCoordinates;
        let (w, h) = ((rect.right - rect.left) as u32, (rect.bottom - rect.top) as u32);
        if w == 0 || h == 0 || w > asprena_core::uac::MAX_SIDE || h > asprena_core::uac::MAX_SIDE {
            return Err((windows::core::Error::from(DXGI_ERROR_NOT_FOUND), Lost { device: false }));
        }
        let rotation = desc.Rotation;
        let src = if turned(rotation) { (h, w) } else { (w, h) };
        let section = Section::new(Header::section_size(w, h), session).map_err(lost(false))?;
        let mut c = Self {
            rect,
            latest: texture(&device, src.0, src.1, false).map_err(lost(true))?,
            staging: texture(&device, src.0, src.1, true).map_err(lost(true))?,
            output,
            device,
            context,
            dup: None,
            rotation,
            src,
            dirty: false,
            section,
            seq: 0,
            last_write: None,
            stats: (0, 0),
            hide_cursor: false,
            gdi: None,
            gdi_failed: false,
        };
        c.redup().map_err(|l| (windows::core::Error::from(DXGI_ERROR_DEVICE_REMOVED), l))?;
        Ok(c)
    }

    /// The section's random id and size, for Asprena.
    pub fn section(&self) -> (u64, u64) {
        (self.section.id, self.section.size)
    }

    /// Makes a new duplication. Fails when the device is gone or the
    /// monitor changed (moved, new size); a duplication that is not possible
    /// yet (just after a desktop switch) is tried again on the next pump.
    fn redup(&mut self) -> Result<(), Lost> {
        match unsafe { self.output.DuplicateOutput(&self.device) } {
            Ok(d) => {
                let desc = unsafe { d.GetDesc() };
                let m = desc.ModeDesc;
                if (m.Width, m.Height) != self.src || desc.Rotation != self.rotation {
                    info!("monitor changed ({}x{}, rotation {}); starting again", m.Width, m.Height, desc.Rotation.0);
                    return Err(Lost { device: false });
                }
                self.dup = Some(d);
            }
            Err(e) if removed(&e) => {
                info!("DuplicateOutput: {e}; the device is gone");
                return Err(Lost { device: true });
            }
            Err(e) => {
                if self.stats.1 < 3 {
                    info!("DuplicateOutput: {e}");
                }
                self.dup = None;
                // Moved, or no longer on the desktop?
                if let Ok(d) = unsafe { self.output.GetDesc() } {
                    if !d.AttachedToDesktop.as_bool() || !rect_eq(&d.DesktopCoordinates, &self.rect) {
                        return Err(Lost { device: false });
                    }
                }
            }
        }
        Ok(())
    }

    /// The duplication was lost: the caller attaches the thread to the input
    /// desktop again before the next `pump`.
    pub fn lost(&self) -> bool {
        self.dup.is_none()
    }

    /// Takes the next picture if one comes within `wait`, and writes the
    /// newest one to the section when it is due.
    pub fn pump(&mut self, wait: Duration) -> Result<(), Lost> {
        if self.dup.is_none() {
            // Lost (the desktop switched, or right after the switch): make a new one.
            self.redup()?;
            if self.dup.is_none() {
                std::thread::sleep(wait.min(Duration::from_millis(5)));
                self.flush();
                return Ok(());
            }
        }
        let dup = self.dup.as_ref().unwrap();
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut res: Option<IDXGIResource> = None;
        match unsafe { dup.AcquireNextFrame(wait.as_millis() as u32, &mut info, &mut res) } {
            Ok(()) => {
                if info.LastPresentTime != 0 || info.AccumulatedFrames > 0 || self.seq == 0 {
                    if let Some(tex) = res.as_ref().and_then(|r| r.cast::<ID3D11Texture2D>().ok()) {
                        let mut d = D3D11_TEXTURE2D_DESC::default();
                        unsafe { tex.GetDesc(&mut d) };
                        if (d.Width, d.Height) == self.src {
                            unsafe { self.context.CopyResource(&self.latest, &tex) };
                            self.dirty = true;
                            self.stats.0 += 1;
                        } else {
                            drop(res);
                            let _ = unsafe { dup.ReleaseFrame() };
                            info!("picture is {}x{}, expected {:?}; starting again", d.Width, d.Height, self.src);
                            return Err(Lost { device: false });
                        }
                    }
                }
                drop(res);
                let _ = unsafe { dup.ReleaseFrame() };
            }
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {}
            Err(e) if removed(&e) => {
                info!("AcquireNextFrame: {e}; the device is gone");
                return Err(Lost { device: true });
            }
            Err(e) => {
                // Seen right after the switch (INVALID_CALL) and when the
                // desktop or the mode changes (ACCESS_LOST): a new
                // duplication fixes it, or tells us to start again.
                self.stats.1 += 1;
                if self.stats.1 <= 3 {
                    info!("AcquireNextFrame: {e}; duplicating again");
                }
                self.dup = None;
            }
        }
        if unsafe { self.device.GetDeviceRemovedReason() }.is_err() {
            return Err(Lost { device: true });
        }
        self.flush();
        Ok(())
    }

    /// Writes the newest picture to the section if it is newer and the last
    /// write was long enough ago. Turns it upright for rotated monitors.
    fn flush(&mut self) {
        if !self.dirty || self.last_write.map(|t| t.elapsed() < MIN_GAP).unwrap_or(false) {
            return;
        }
        let (w, h) = ((self.rect.right - self.rect.left) as usize, (self.rect.bottom - self.rect.top) as usize);
        if self.hide_cursor && !self.gdi_failed {
            if self.gdi.is_none() {
                self.gdi = Gdi::new(w as i32, h as i32);
            }
            let read = self.gdi.as_ref().is_some_and(|g| g.read(self.rect.left, self.rect.top, w as i32, h as i32));
            if read {
                let bits = self.gdi.as_ref().unwrap().bits;
                // GDI leaves alpha at 0; the panel wants it opaque.
                unsafe { self.write_section(w, h, w * 4, bits, |p| p | 0xFF00_0000) };
                self.dirty = false;
                self.last_write = Some(Instant::now());
                return;
            }
            info!("GDI read failed; showing the duplicated picture (with the cursor)");
            self.gdi = None;
            self.gdi_failed = true;
        }
        let (sw, sh) = (self.src.0 as usize, self.src.1 as usize);
        unsafe {
            self.context.CopyResource(&self.staging, &self.latest);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            if self.context.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut m)).is_err() {
                return;
            }
            let pitch = m.RowPitch as usize;
            let src = m.pData as *const u8;
            let base = self.section.base();
            let stride = w * 4;
            let seq = self.section.seq();
            seq.store(self.seq + 1, Ordering::SeqCst);
            fence(Ordering::SeqCst);
            std::ptr::write_unaligned(base.add(Header::WIDTH) as *mut u32, w as u32);
            std::ptr::write_unaligned(base.add(Header::HEIGHT) as *mut u32, h as u32);
            std::ptr::write_unaligned(base.add(Header::STRIDE) as *mut u32, stride as u32);
            let dst = base.add(Header::BYTES);
            let r = self.rotation;
            if !turned(r) && r != DXGI_MODE_ROTATION_ROTATE180 {
                for y in 0..h {
                    std::ptr::copy_nonoverlapping(src.add(y * pitch), dst.add(y * stride), stride);
                }
            } else {
                // Desktop pixel (x, y) from the unrotated picture (sw x sh).
                for y in 0..h {
                    let row = dst.add(y * stride) as *mut u32;
                    for x in 0..w {
                        let (sx, sy) = if r == DXGI_MODE_ROTATION_ROTATE90 {
                            (sw - 1 - y, x)
                        } else if r == DXGI_MODE_ROTATION_ROTATE270 {
                            (y, sh - 1 - x)
                        } else {
                            (sw - 1 - x, sh - 1 - y)
                        };
                        let p = std::ptr::read_unaligned(src.add(sy * pitch + sx * 4) as *const u32);
                        std::ptr::write_unaligned(row.add(x), p);
                    }
                }
            }
            self.context.Unmap(&self.staging, 0);
            fence(Ordering::SeqCst);
            self.seq += 2;
            seq.store(self.seq, Ordering::SeqCst);
        }
        self.dirty = false;
        self.last_write = Some(Instant::now());
    }

    /// Writes an upright picture (rows of `pitch` bytes at `src`) to the
    /// section under its sequence lock, passing each pixel through `px`.
    unsafe fn write_section(&mut self, w: usize, h: usize, pitch: usize, src: *const u8, px: impl Fn(u32) -> u32) {
        let base = self.section.base();
        let stride = w * 4;
        let seq = self.section.seq();
        seq.store(self.seq + 1, Ordering::SeqCst);
        fence(Ordering::SeqCst);
        std::ptr::write_unaligned(base.add(Header::WIDTH) as *mut u32, w as u32);
        std::ptr::write_unaligned(base.add(Header::HEIGHT) as *mut u32, h as u32);
        std::ptr::write_unaligned(base.add(Header::STRIDE) as *mut u32, stride as u32);
        let dst = base.add(Header::BYTES);
        for y in 0..h {
            let s = src.add(y * pitch) as *const u32;
            let d = dst.add(y * stride) as *mut u32;
            for x in 0..w {
                std::ptr::write_unaligned(d.add(x), px(std::ptr::read_unaligned(s.add(x))));
            }
        }
        fence(Ordering::SeqCst);
        self.seq += 2;
        seq.store(self.seq, Ordering::SeqCst);
    }
}
