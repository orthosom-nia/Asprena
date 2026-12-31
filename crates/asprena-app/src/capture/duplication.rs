//! A whole screen by Desktop Duplication: the compositor does less than half of the extra work
//! that Windows.Graphics.Capture makes it do (measured), and the picture is less late at
//! worst. Whatever it cannot do is an error, and WGC does it: windows, turned screens, one on
//! another GPU, the cursor in the picture. A screen is duplicated once per program: the panels
//! that show it share one `Duplication` (`shared.rs`).

use std::time::{Duration, Instant};

use ::windows::Win32::Foundation::{POINT, RECT};
use ::windows::Win32::Graphics::Direct3D11::*;
use ::windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED};
use ::windows::Win32::Graphics::Dxgi::*;
use ::windows::Win32::Graphics::Gdi::PtInRect;
use ::windows::Win32::UI::WindowsAndMessaging::{GetCursorInfo, CURSORINFO, CURSOR_SHOWING};
use anyhow::{anyhow, bail, Result};
use asprena_gui::PixelRect;
use windows::core::Interface;

use super::{windows::find_monitor, CaptureFrame};

/// Lost (another mode, a UAC prompt, a game taking the screen): tried again this often …
const RETRY: Duration = Duration::from_millis(250);
/// … and this long, then WGC gets its turn.
const GIVE_UP: Duration = Duration::from_secs(2);
/// Fall back to a full copy when a frame reports more dirty rects than this.
const MAX_DIRTY_RECTS: usize = 32;

pub struct Duplication {
    index: u32,
    monitor: String,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    output: IDXGIOutput1,
    /// None while it is lost.
    from: Option<IDXGIOutputDuplication>,
    lost_at: Instant,
    tried_at: Instant,
    /// Nothing came from `from` yet.
    first: bool,
    /// `copy` may lack changes made while there was no duplicate: the next picture is copied whole.
    stale: bool,
    /// The newest picture. The duplicate goes back at once: Windows puts nothing new into
    /// one that is held.
    copy: Option<(ID3D11Texture2D, u32, u32)>,
    /// All that the newest picture changed in `copy`; None: it was copied whole.
    changed: Option<PixelRect>,
}

impl Duplication {
    pub fn new(index: u32, monitor: &str, device: Option<&ID3D11Device>) -> Result<Self> {
        let device = device.ok_or_else(|| anyhow!("no D3D11 device"))?.clone();
        let (output, from) = open(index, monitor, &device)?;
        let (context, now) = (unsafe { device.GetImmediateContext() }?, Instant::now());
        Ok(Self { index, monitor: monitor.to_string(), device, context, output, from: Some(from), lost_at: now, tried_at: now, first: true, stale: true, copy: None, changed: None })
    }

    /// Held GPU textures and their estimated bytes (for `ASPRENA_PROFILE=1`).
    pub(super) fn gpu_bytes(&self) -> (usize, u64) {
        self.copy
            .as_ref()
            .map_or((0, 0), |(_, w, h)| (1, u64::from(*w) * u64::from(*h) * 4))
    }

    /// The newest picture. `next`: the one before it was taken too.
    pub fn latest(&self, next: bool) -> Option<CaptureFrame> {
        let changed = self.changed.filter(|_| next);
        self.copy.as_ref().map(|(texture, width, height)| CaptureFrame::Gpu { texture: texture.clone(), width: *width, height: *height, changed })
    }

    /// True: `latest` is a new picture. False: nothing on the screen changed.
    pub fn poll(&mut self) -> Result<bool> {
        if self.from.is_none() {
            if self.tried_at.elapsed() < RETRY {
                return Ok(false);
            }
            self.tried_at = Instant::now();
            match open(self.index, &self.monitor, &self.device) {
                Ok((output, from)) => (self.output, self.from, self.first, self.stale) = (output, Some(from), true, true),
                Err(e) if self.lost_at.elapsed() > GIVE_UP => return Err(e),
                Err(_) => return Ok(false),
            }
        }
        let Some(from) = self.from.clone() else { return Ok(false) };
        let (mut info, mut picture) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
        match unsafe { from.AcquireNextFrame(0, &mut info, &mut picture) } {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
            Err(e) => {
                log::debug!("screen duplication lost: {e}");
                (self.from, self.lost_at) = (None, Instant::now());
                return Ok(false);
            }
        }
        // It does so while anything captures with WGC, also another program. A cursor that is
        // apart is told of at once, and then when it moves. Check before copying the frame.
        let (first, told) = (std::mem::replace(&mut self.first, false), info.LastMouseUpdateTime != 0);
        if (told && !info.PointerPosition.Visible.as_bool() || first && !told) && self.has_cursor() {
            drop(picture);
            unsafe { from.ReleaseFrame() }.ok();
            bail!("Windows draws the cursor into the picture");
        }
        // Without a new picture only the cursor moved. The first one may come so too, and is
        // blank then (measured, nearly each time after WGC): the screen's picture follows.
        // A stale copy stays stale until that real picture arrives, and is then
        // refreshed with a full copy (see `copy`); the blank frame never replaces it.
        let new = info.LastPresentTime != 0;
        let copied = match picture.filter(|_| new) {
            Some(p) => p.cast().map_err(Into::into).and_then(|p| self.copy(&from, &info, &p)),
            None => Ok(()),
        };
        unsafe { from.ReleaseFrame() }.ok();
        copied?;
        Ok(new && self.copy.is_some())
    }

    fn copy(
        &mut self,
        from: &IDXGIOutputDuplication,
        info: &DXGI_OUTDUPL_FRAME_INFO,
        picture: &ID3D11Texture2D,
    ) -> Result<()> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { picture.GetDesc(&mut desc) };
        if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            bail!("the screen has pixel format {}", desc.Format.0);
        }
        let recreated = self.copy.as_ref().is_none_or(|(_, w, h)| (*w, *h) != (desc.Width, desc.Height));
        if recreated {
            (desc.Usage, desc.BindFlags, desc.CPUAccessFlags, desc.MiscFlags) = (D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE.0 as u32, 0, 0);
            let mut texture = None;
            unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut texture)) }?;
            self.copy = texture.map(|t| (t, desc.Width, desc.Height));
        }
        self.changed = None;
        let Some((texture, width, height)) = &self.copy else {
            return Ok(());
        };
        if !recreated && !self.stale && info.TotalMetadataBufferSize > 0 {
            if let Some((boxes, count)) = dirty_boxes(from, *width, *height) {
                let mut changed = PixelRect::EMPTY;
                for area in &boxes[..count] {
                    changed = changed.union(PixelRect { left: area.left as i32, top: area.top as i32, right: area.right as i32, bottom: area.bottom as i32 });
                    unsafe {
                        self.context.CopySubresourceRegion(
                            texture,
                            0,
                            area.left,
                            area.top,
                            0,
                            picture,
                            0,
                            Some(area),
                        );
                    }
                }
                self.changed = Some(changed);
                return Ok(());
            }
        }
        unsafe { self.context.CopyResource(texture, picture) };
        self.stale = false;
        Ok(())
    }

    /// The cursor shows on this screen.
    fn has_cursor(&self) -> bool {
        let mut c = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
        let shows = unsafe { GetCursorInfo(&mut c) }.is_ok() && c.flags == CURSOR_SHOWING;
        let POINT { x, y } = c.ptScreenPos;
        shows && unsafe { self.output.GetDesc() }.is_ok_and(|d| unsafe { PtInRect(&d.DesktopCoordinates, POINT { x, y }) }.as_bool())
    }
}

/// Which screen a `CaptureSource::Monitor` is now (its `HMONITOR`): the key its panels share a
/// duplicate by.
pub fn screen(index: u32, monitor: &str) -> Result<isize> {
    Ok(find_monitor(index, monitor)?.1.hmon.0 as isize)
}

fn open(index: u32, monitor: &str, device: &ID3D11Device) -> Result<(IDXGIOutput1, IDXGIOutputDuplication)> {
    let (_, wanted) = find_monitor(index, monitor)?;
    let adapter = unsafe { device.cast::<IDXGIDevice>()?.GetAdapter() }?;
    for i in 0.. {
        let Ok(output) = (unsafe { adapter.EnumOutputs(i) }) else { break };
        let desc = unsafe { output.GetDesc() }?;
        if desc.Monitor != wanted.hmon {
            continue;
        }
        if ![DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED].contains(&desc.Rotation) {
            bail!("the screen is turned");
        }
        let output: IDXGIOutput1 = output.cast()?;
        let from = unsafe { output.DuplicateOutput(device) }?;
        return Ok((output, from));
    }
    bail!("the screen is on another GPU")
}

/// Returns clamped dirty regions to copy, or `None` to fall back to a full `CopyResource`.
fn dirty_boxes(
    from: &IDXGIOutputDuplication,
    width: u32,
    height: u32,
) -> Option<([D3D11_BOX; MAX_DIRTY_RECTS], usize)> {
    // Any move rect falls back to a full copy. A 1-element buffer suffices: 0 bytes means
    // no moves; >0 bytes or DXGI_ERROR_MORE_DATA (or any error) means fall back.
    let mut move_rect = DXGI_OUTDUPL_MOVE_RECT::default();
    let mut move_bytes = 0u32;
    let move_res = unsafe {
        from.GetFrameMoveRects(
            std::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>() as u32,
            &mut move_rect,
            &mut move_bytes,
        )
    };
    if move_res.is_err() || move_bytes > 0 {
        return None;
    }

    let mut rects = [RECT::default(); MAX_DIRTY_RECTS];
    let mut dirty_bytes = 0u32;
    let dirty_res = unsafe {
        from.GetFrameDirtyRects(
            std::mem::size_of_val(&rects) as u32,
            rects.as_mut_ptr(),
            &mut dirty_bytes,
        )
    };
    if dirty_res.is_err() {
        return None;
    }
    let count = (dirty_bytes as usize) / std::mem::size_of::<RECT>();
    if count == 0 || count > rects.len() {
        return None;
    }
    select_dirty_boxes(&rects[..count], width, height)
}

/// Clamps dirty rects to `[0..width, 0..height]` and rejects frames whose dirty area
/// exceeds half the screen (or has no valid rects), falling back to a full copy.
fn select_dirty_boxes(
    rects: &[RECT],
    width: u32,
    height: u32,
) -> Option<([D3D11_BOX; MAX_DIRTY_RECTS], usize)> {
    if rects.is_empty() || rects.len() > MAX_DIRTY_RECTS || width == 0 || height == 0 {
        return None;
    }
    let max_w = i32::try_from(width).ok()?;
    let max_h = i32::try_from(height).ok()?;
    let half_area = u64::from(width) * u64::from(height) / 2;
    let mut boxes = [D3D11_BOX::default(); MAX_DIRTY_RECTS];
    let mut count = 0usize;
    let mut dirty_area = 0u64;
    for r in rects {
        let left = r.left.clamp(0, max_w) as u32;
        let top = r.top.clamp(0, max_h) as u32;
        let right = r.right.clamp(0, max_w) as u32;
        let bottom = r.bottom.clamp(0, max_h) as u32;
        if left >= right || top >= bottom {
            continue;
        }
        dirty_area = dirty_area.saturating_add(u64::from(right - left) * u64::from(bottom - top));
        if dirty_area > half_area {
            return None;
        }
        boxes[count] = D3D11_BOX { left, top, front: 0, right, bottom, back: 1 };
        count += 1;
    }
    (count > 0).then_some((boxes, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first picture of a new duplicate is the screen, not a blank one (alpha 0).
    #[test]
    fn the_first_picture_is_not_blank() {
        let _turn = super::super::SCREEN.lock().unwrap_or_else(|e| e.into_inner());
        let device = super::super::tests::device().unwrap();
        let context = unsafe { device.GetImmediateContext() }.unwrap();
        for _ in 0..5 {
            let mut d = Duplication::new(0, "", Some(&device)).unwrap();
            // An error is the cursor in the picture: WGC's turn, nothing to see here.
            let first = (0..30).find_map(|_| {
                std::thread::sleep(Duration::from_millis(10));
                d.poll().map(|new| new.then(|| d.latest(true)).flatten()).transpose()
            });
            let Some(Ok(CaptureFrame::Gpu { texture, width, height, .. })) = first else { continue };
            let desc = D3D11_TEXTURE2D_DESC { Width: width, Height: 1, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: ::windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0 };
            let mut row = None;
            unsafe {
                device.CreateTexture2D(&desc, None, Some(&mut row)).unwrap();
                let row = row.unwrap();
                let area = D3D11_BOX { left: 0, top: height / 2, front: 0, right: width, bottom: height / 2 + 1, back: 1 };
                context.CopySubresourceRegion(&row, 0, 0, 0, 0, &texture, 0, Some(&area));
                let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                context.Map(&row, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
                let seen = std::slice::from_raw_parts(m.pData as *const u8, width as usize * 4).chunks_exact(4).any(|p| p[3] != 0);
                context.Unmap(&row, 0);
                assert!(seen, "a blank picture");
            }
        }
    }

    #[test]
    fn dirty_boxes_clamps_and_accepts_small_rects() {
        let rects = [
            RECT { left: -10, top: 20, right: 100, bottom: 80 },
            RECT { left: 500, top: 500, right: 500, bottom: 600 }, // empty, skipped
        ];
        let (boxes, count) = select_dirty_boxes(&rects, 1920, 1080).unwrap();
        assert_eq!(count, 1);
        assert_eq!(boxes[0], D3D11_BOX { left: 0, top: 20, front: 0, right: 100, bottom: 80, back: 1 });
    }

    #[test]
    fn dirty_boxes_falls_back_on_large_area_or_too_many_or_empty() {
        assert!(select_dirty_boxes(&[], 1920, 1080).is_none());
        let big = [RECT { left: 0, top: 0, right: 1920, bottom: 541 }];
        assert!(select_dirty_boxes(&big, 1920, 1080).is_none());
        let many = [RECT { left: 0, top: 0, right: 2, bottom: 2 }; MAX_DIRTY_RECTS + 1];
        assert!(select_dirty_boxes(&many, 1920, 1080).is_none());
    }
}
