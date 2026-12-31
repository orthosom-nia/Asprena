//! Post-processing of desktop panels (desktop_set_filter and the plugin's filter()).
//! One process: the plugin gets textures of the device Asprena renders with (the one
//! overlay_get_d3d11_device gives), no shared handles. A frame captured to CPU memory
//! (GDI, test pattern) is put on the GPU first.

use std::cell::RefCell;
use std::collections::HashMap;

use anyhow::{Context, Result};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

use super::abi::*;
use super::{ctx, HostData};
use crate::capture::CaptureFrame;

#[derive(Default)]
pub(super) struct Filter {
    /// The plugin that post-processes every panel.
    owner: RefCell<Option<String>>,
    /// Per panel: (source for CPU frames, result), with their size.
    targets: RefCell<HashMap<String, (Option<ID3D11Texture2D>, ID3D11Texture2D, u32, u32)>>,
}

impl Filter {
    pub(super) fn gpu_usage(&self) -> (usize, u64) {
        let mut count = 0usize;
        let mut bytes = 0u64;
        for (src, _, w, h) in self.targets.borrow().values() {
            let n = 1 + usize::from(src.is_some());
            count += n;
            bytes += u64::from(*w) * u64::from(*h) * 4 * n as u64;
        }
        (count, bytes)
    }
}

fn texture(dev: &ID3D11Device, w: u32, h: u32, target: bool, data: Option<&[u8]>) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | if target { D3D11_BIND_RENDER_TARGET.0 } else { 0 }) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = data.map(|d| D3D11_SUBRESOURCE_DATA { pSysMem: d.as_ptr() as _, SysMemPitch: w * 4, SysMemSlicePitch: 0 });
    let mut t = None;
    unsafe { dev.CreateTexture2D(&desc, init.as_ref().map(|i| i as *const _), Some(&mut t))? };
    t.context("no texture")
}

impl super::Plugins {
    /// Plugins draw with this device (Asprena's renderer), so filter textures need no copy
    /// between devices. Call before plugins load.
    pub fn set_device(&self, dev: &ID3D11Device) {
        let ctx = unsafe { dev.GetImmediateContext() };
        match ctx {
            Ok(c) => *self.shared.device.borrow_mut() = Some((dev.clone(), c)),
            Err(e) => log::warn!("plugins: no device context: {e}"),
        }
    }

    /// Plugins used the renderer's context: reset its state so Asprena draws as before.
    pub(super) fn reset_device_state(&self) {
        if let Some((_, c)) = self.shared.device.borrow().as_ref() {
            unsafe { c.ClearState() };
        }
    }

    /// True while a plugin post-processes panels.
    pub fn filtering(&self) -> bool {
        self.shared.filter.owner.borrow().is_some()
    }

    /// Runs the filter plugin on one panel's new frame. `name` is the app's panel name,
    /// `id` the number plugins know it by. None: show the frame as it is.
    pub fn filter_frame(&self, name: &str, id: u32, frame: &CaptureFrame) -> Option<CaptureFrame> {
        let owner = self.shared.filter.owner.borrow().clone()?;
        let p = self.loaded.iter().find(|p| p.manifest.id == owner)?;
        let f = p.table.filter?;
        let (dev, _) = self.shared.device.borrow().clone()?;
        match self.prepare(&dev, name, frame) {
            Ok((src, dst, w, h)) => {
                self.call(p, "filter", || unsafe { f(p.table.plugin_data, id, src.as_raw(), dst.as_raw()) });
                Some(CaptureFrame::Gpu { texture: dst, width: w, height: h, changed: None })
            }
            Err(e) => {
                log::warn!("filter {name}: {e:#}");
                None
            }
        }
    }

    /// The source texture (the captured one, or the CPU frame uploaded) and the result.
    fn prepare(&self, dev: &ID3D11Device, name: &str, frame: &CaptureFrame) -> Result<(ID3D11Texture2D, ID3D11Texture2D, u32, u32)> {
        let (w, h) = frame.size();
        anyhow::ensure!(w > 0 && h > 0, "empty frame");
        if let CaptureFrame::Cpu { pixels, .. } = frame {
            anyhow::ensure!(pixels.len() >= w as usize * h as usize * 4, "short frame");
        }
        let mut targets = self.shared.filter.targets.borrow_mut();
        let cpu = matches!(frame, CaptureFrame::Cpu { .. });
        let fresh = !targets.get(name).is_some_and(|t| (t.2, t.3) == (w, h) && t.0.is_some() == cpu);
        if fresh {
            let src = if cpu { Some(texture(dev, w, h, false, None)?) } else { None };
            targets.insert(name.to_string(), (src, texture(dev, w, h, true, None)?, w, h));
        }
        let (src, dst, ..) = targets.get(name).unwrap();
        let src = match frame {
            CaptureFrame::Gpu { texture, .. } => texture.clone(),
            CaptureFrame::Cpu { pixels, bgra, .. } => {
                // Filter plugins expect BGRA with opaque alpha on the GPU.
                let mut buf = Vec::with_capacity(pixels.len());
                if *bgra {
                    for px in pixels.chunks_exact(4) {
                        buf.extend_from_slice(&[px[0], px[1], px[2], 255]);
                    }
                } else {
                    for px in pixels.chunks_exact(4) {
                        buf.extend_from_slice(&[px[2], px[1], px[0], 255]);
                    }
                }
                let src = src.clone().context("no source texture")?;
                let (_, c) = self.shared.device.borrow().clone().context("no device")?;
                unsafe { c.UpdateSubresource(&src, 0, None, buf.as_ptr() as _, w * 4, 0) };
                src
            }
        };
        Ok((src, dst.clone(), w, h))
    }

    /// The panels there are now: the textures of others go.
    pub fn filter_keep(&self, panels: &[asprena_core::config::PanelConfig]) {
        self.shared.filter.targets.borrow_mut().retain(|name, _| panels.iter().any(|p| p.id == *name));
    }

    pub(super) fn stop_filter_of(&self, plugin: &str) {
        let mut o = self.shared.filter.owner.borrow_mut();
        if o.as_deref() == Some(plugin) {
            *o = None;
            self.shared.filter.targets.borrow_mut().clear();
        }
    }
}

pub(super) unsafe extern "C" fn host_desktop_set_filter(h: HostData, on: i32) -> AspResult {
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    if on != 0 && !c.has_filter.get() {
        // No filter callback to run: taking the one filter place would only block
        // a plugin that has one.
        return ASP_ERR_UNAVAILABLE;
    }
    let mut owner = c.shared.filter.owner.borrow_mut();
    match (on != 0, owner.as_deref()) {
        (true, Some(o)) if o != c.manifest.id => ASP_ERR_BUSY,
        (true, _) => {
            *owner = Some(c.manifest.id.clone());
            ASP_OK
        }
        (false, Some(o)) if o == c.manifest.id => {
            *owner = None;
            c.shared.filter.targets.borrow_mut().clear();
            ASP_OK
        }
        (false, _) => ASP_OK,
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{test_ctx, test_h};
    use super::super::Plugins;
    use super::*;

    #[test]
    fn one_filter_at_a_time() {
        let ps = Plugins::new(None);
        let a = test_ctx(&ps);
        let mut b = test_ctx(&ps);
        b.manifest.id = "other".into();
        let (ha, hb) = (test_h(&a), test_h(&b));
        unsafe {
            assert_eq!(host_desktop_set_filter(ha, 1), ASP_OK);
            assert!(ps.filtering());
            assert_eq!(host_desktop_set_filter(hb, 1), ASP_ERR_BUSY);
            assert_eq!(host_desktop_set_filter(hb, 0), ASP_OK, "not its own: nothing changes");
            assert!(ps.filtering());
            assert_eq!(host_desktop_set_filter(ha, 0), ASP_OK);
            assert!(!ps.filtering());
            assert_eq!(host_desktop_set_filter(hb, 1), ASP_OK);
        }
        ps.stop_filter_of("other");
        assert!(!ps.filtering());
        // A plugin with no filter callback cannot take the place.
        let mut no_filter = test_ctx(&ps);
        no_filter.manifest.id = "plain".into();
        no_filter.has_filter.set(false);
        let hp = test_h(&no_filter);
        unsafe {
            assert_eq!(host_desktop_set_filter(hp, 1), ASP_ERR_UNAVAILABLE);
            assert!(!ps.filtering());
            assert_eq!(host_desktop_set_filter(ha, 1), ASP_OK, "still free for a real filter");
        }
    }

    #[test]
    fn cpu_frames_go_to_the_gpu_and_targets_are_kept() {
        let ps = Plugins::new(None);
        let (dev, _) = super::super::create_device().unwrap();
        ps.set_device(&dev);
        let frame = CaptureFrame::Cpu { width: 4, height: 2, pixels: std::sync::Arc::new(vec![200u8; 4 * 2 * 4]), bgra: false };
        let (src, dst, w, h) = ps.prepare(&dev, "p", &frame).unwrap();
        assert_eq!((w, h), (4, 2));
        let (src2, dst2, ..) = ps.prepare(&dev, "p", &frame).unwrap();
        assert!(src == src2 && dst == dst2, "same size: kept");
        let big = CaptureFrame::Cpu { width: 8, height: 2, pixels: std::sync::Arc::new(vec![0u8; 8 * 2 * 4]), bgra: false };
        let (_, dst3, w, _) = ps.prepare(&dev, "p", &big).unwrap();
        assert!(w == 8 && dst3 != dst);
        // Without a filter plugin the frame is shown as it is.
        assert!(ps.filter_frame("p", 1, &frame).is_none());
        let panel = asprena_core::config::PanelConfig { id: "p".into(), ..Default::default() };
        ps.filter_keep(&[panel]);
        assert_eq!(ps.shared.filter.gpu_usage().0, 2, "still there: kept");
        ps.filter_keep(&[]);
        assert_eq!(ps.shared.filter.gpu_usage().0, 0);
        let _ = src;
    }
}
