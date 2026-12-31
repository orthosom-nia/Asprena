//! Direct3D 11 renderer.
//!
//! The overlay texture is BGRA8 (the format SteamVR prefers) and captures
//! are uploaded as BGRA8 too, so shaders always work in logical RGBA
//! and the hardware swizzles on read/write.

use std::collections::HashMap;
use std::ffi::c_void;

use anyhow::{anyhow, Context, Result};
use windows::core::{s, Interface, Owned, HRESULT};
use windows::Win32::Foundation::{DXGI_STATUS_OCCLUDED, HMODULE, HWND, LUID, RECT, S_OK};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

use super::{Background, CaptureImage, GuiFrame, RenderTexture, SurfaceRenderer};
use asprena_gui::{Atlas, Color, PixelRect, Region};

mod gui;

// Shaders are compiled ahead of time (shaders/*.hlsl -> shaders/bin/*.dxbc with
// tools/compile-shaders.ps1), so startup neither loads d3dcompiler_47.dll nor compiles.
// build.rs refuses to build when a .hlsl no longer matches the copy it was compiled from.
const VS_CODE: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/bin/ui_vs.dxbc"));
const PS_BG_CODE: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/bin/bg_ps.dxbc"));
const PS_BG_PLAIN_CODE: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/bin/bg_ps_plain.dxbc"));

#[repr(C)]
#[derive(Clone, Copy)]
struct GpuVertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: u32,
}

/// Types whose bytes can go to the GPU as they are: plain numbers, no padding.
unsafe trait Plain: Copy {}
unsafe impl Plain for GpuVertex {}
const _: () = assert!(std::mem::size_of::<GpuVertex>() == 20);

fn as_bytes<T: Plain>(s: &[T]) -> &[u8] {
    // SAFETY: T is plain data with no padding (Plain); u8 has no alignment.
    unsafe { std::slice::from_raw_parts(s.as_ptr().cast(), std::mem::size_of_val(s)) }
}

const VERTEX_STRIDE: u32 = std::mem::size_of::<GpuVertex>() as u32;

/// Replaces what is in a dynamic buffer, which has room for it.
unsafe fn write_buffer(context: &ID3D11DeviceContext, buffer: &ID3D11Buffer, data: &[u8]) -> Result<()> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    context.Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
    std::ptr::copy_nonoverlapping(data.as_ptr(), mapped.pData.cast(), data.len());
    context.Unmap(buffer, 0);
    Ok(())
}

struct Capture {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
}

/// A surface's picture, and the copy SteamVR reads itself (`TextureType_DXGISharedHandle`), in its
/// own process at its own time. Given a texture the usual way, SteamVR's library copies it into
/// three of its own in turn and tells SteamVR with a GPU semaphore when each is done; SteamVR may
/// not open that of an elevated program, and showed copies not yet made: older pictures.
/// With a single copy there is no older picture to show, and nothing to wait for: SteamVR reads it
/// anew for each frame, so the next picture shows as soon as the GPU has copied it.
struct Target {
    /// Drawn into; keeps what does not change.
    texture: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    /// Each picture comes by one copy (of what changed): SteamVR may be reading it.
    copy: ID3D11Texture2D,
    width: u32,
    height: u32,
    /// Holds a whole picture, so a part of it can be redrawn.
    drawn: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PresentOutcome {
    Shown,
    Occluded,
    Skipped(HRESULT),
    Failed(HRESULT),
}

fn classify_present(hr: HRESULT) -> PresentOutcome {
    if hr == S_OK {
        PresentOutcome::Shown
    } else if hr == DXGI_STATUS_OCCLUDED {
        PresentOutcome::Occluded
    } else if hr.is_err() {
        PresentOutcome::Failed(hr)
    } else {
        PresentOutcome::Skipped(hr)
    }
}

struct SwapChain {
    swapchain: IDXGISwapChain1,
    rtv: Option<ID3D11RenderTargetView>,
    width: u32,
    height: u32,
    /// What changed since each of the two buffers was drawn; the next one
    /// to draw comes first.
    stale: [Region; 2],
    /// Present returned DXGI_STATUS_OCCLUDED; skip drawing until a test present clears it.
    occluded: bool,
}

pub struct D3d11Renderer {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps_bg: ID3D11PixelShader,
    ps_bg_plain: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    sampler: ID3D11SamplerState,
    /// Bilinear, for scaling captures smoothly.
    sampler_linear: ID3D11SamplerState,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
    bg_cb: ID3D11Buffer,
    targets: HashMap<String, Target>,
    /// Copies of plugins' own screens for SteamVR (`share_copy`).
    shared: HashMap<String, ID3D11Texture2D>,
    /// Surface being drawn (names its capture).
    ns: String,
    captures: HashMap<String, Capture>,
    /// Views of GPU capture textures, kept while the texture stays the same
    /// (a capture reuses one texture), instead of one new view per draw.
    gpu_views: HashMap<String, (ID3D11Texture2D, ID3D11ShaderResourceView)>,
    /// What is drawn goes through this buffer, grown when too small.
    vbuf: Option<(ID3D11Buffer, usize)>,
    swapchain: Option<SwapChain>,
    /// Whether the desktop window wants a swap chain (false while hidden in the tray).
    swapchain_wanted: bool,
    gui: gui::Gui,
    /// The GPU asked for (SteamVR's, see `move_to`); None: the one Windows gives.
    /// A device made again after it was lost stays on it.
    wanted: Option<LUID>,
}

/// An LUID as one number (OpenVR gives SteamVR's GPU so).
pub fn luid_u64(l: LUID) -> u64 {
    (u64::from(l.HighPart as u32) << 32) | u64::from(l.LowPart)
}

pub fn luid_from_u64(v: u64) -> LUID {
    LUID { LowPart: v as u32, HighPart: (v >> 32) as i32 }
}

/// Estimated byte size of a 2D texture from its D3D11 descriptor (for `ASPRENA_PROFILE=1`).
pub(crate) fn texture_bytes(tex: &ID3D11Texture2D) -> u64 {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { tex.GetDesc(&mut desc) };
    let bpp: u64 = match desc.Format {
        DXGI_FORMAT_R8_UNORM | DXGI_FORMAT_A8_UNORM => 1,
        DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R16G16B16A16_UNORM => 8,
        _ => 4,
    };
    u64::from(desc.Width) * u64::from(desc.Height) * u64::from(desc.ArraySize.max(1)) * bpp
}

fn adapter_by_luid(luid: LUID) -> windows::core::Result<IDXGIAdapter1> {
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory1()?;
        factory.EnumAdapterByLuid(luid)
    }
}

impl D3d11Renderer {
    pub fn new(hwnd: HWND, width: u32, height: u32) -> Result<Self> {
        let mut renderer = Self::without_window()?;
        unsafe { renderer.create_swapchain(hwnd, width, height)? };
        Ok(renderer)
    }

    fn without_window() -> Result<Self> {
        Self::without_window_on(None)
    }

    /// On the GPU `wanted`, or (None, or that GPU cannot be had) the one Windows gives.
    fn without_window_on(wanted: Option<LUID>) -> Result<Self> {
        unsafe {
            let mut device = None;
            let mut context = None;
            let mut level = D3D_FEATURE_LEVEL_11_0;
            let levels = [
                D3D_FEATURE_LEVEL_11_1,
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
                D3D_FEATURE_LEVEL_10_0,
            ];
            // The driver's own threads are for heavy drawing. For the little drawn here they only
            // cost: a third of Asprena's CPU time and 5 MB (NVIDIA, measured).
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS;
            let adapter = wanted.and_then(|luid| match adapter_by_luid(luid) {
                Ok(a) => Some(a),
                Err(e) => {
                    log::warn!("GPU {:#x} cannot be had ({e}); using the one Windows gives", luid_u64(luid));
                    None
                }
            });
            let mut res = Err(windows::core::Error::empty());
            if let Some(adapter) = &adapter {
                // With an adapter the driver type must be UNKNOWN.
                res = D3D11CreateDevice(
                    adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    flags,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    Some(&mut level),
                    Some(&mut context),
                );
                if let Err(e) = &res {
                    log::warn!("no D3D11 device on the GPU asked for ({e}); using the one Windows gives");
                }
            }
            if !matches!(res, Ok(())) || device.is_none() || context.is_none() {
                (device, context) = (None, None);
                res = D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    flags,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    Some(&mut level),
                    Some(&mut context),
                );
            }
            let (device, context) = match res {
                Ok(()) if device.is_some() && context.is_some() => {
                    (device.unwrap(), context.unwrap())
                }
                _ => {
                    let mut device = None;
                    let mut context = None;
                    D3D11CreateDevice(
                        None,
                        D3D_DRIVER_TYPE_WARP,
                        HMODULE::default(),
                        flags,
                        Some(&levels),
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        Some(&mut level),
                        Some(&mut context),
                    )?;
                    (
                        device.ok_or_else(|| anyhow!("no D3D11 device"))?,
                        context.ok_or_else(|| anyhow!("no D3D11 context"))?,
                    )
                }
            };

            let mut vs = None;
            device.CreateVertexShader(
                VS_CODE,
                None::<&ID3D11ClassLinkage>,
                Some(&mut vs),
            )?;
            let mut ps_bg = None;
            device.CreatePixelShader(
                PS_BG_CODE,
                None::<&ID3D11ClassLinkage>,
                Some(&mut ps_bg),
            )?;
            let mut ps_bg_plain = None;
            device.CreatePixelShader(
                PS_BG_PLAIN_CODE,
                None::<&ID3D11ClassLinkage>,
                Some(&mut ps_bg_plain),
            )?;

            let elems = [
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: s!("POSITION"),
                    SemanticIndex: 0,
                    Format: DXGI_FORMAT_R32G32_FLOAT,
                    InputSlot: 0,
                    AlignedByteOffset: 0,
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                    InstanceDataStepRate: 0,
                },
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: s!("TEXCOORD"),
                    SemanticIndex: 0,
                    Format: DXGI_FORMAT_R32G32_FLOAT,
                    InputSlot: 0,
                    AlignedByteOffset: 8,
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                    InstanceDataStepRate: 0,
                },
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: s!("COLOR"),
                    SemanticIndex: 0,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    InputSlot: 0,
                    AlignedByteOffset: 16,
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                    InstanceDataStepRate: 0,
                },
            ];
            let mut layout = None;
            device.CreateInputLayout(&elems, VS_CODE, Some(&mut layout))?;

            let sampler_desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_POINT,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: 0.0,
                ..Default::default()
            };
            let mut sampler = None;
            device.CreateSamplerState(&sampler_desc, Some(&mut sampler))?;
            let linear_desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                ..sampler_desc
            };
            let mut sampler_linear = None;
            device.CreateSamplerState(&linear_desc, Some(&mut sampler_linear))?;

            let mut blend_desc = D3D11_BLEND_DESC::default();
            blend_desc.RenderTarget[0].BlendEnable = true.into();
            blend_desc.RenderTarget[0].SrcBlend = D3D11_BLEND_ONE;
            blend_desc.RenderTarget[0].DestBlend = D3D11_BLEND_INV_SRC_ALPHA;
            blend_desc.RenderTarget[0].BlendOp = D3D11_BLEND_OP_ADD;
            blend_desc.RenderTarget[0].SrcBlendAlpha = D3D11_BLEND_ONE;
            blend_desc.RenderTarget[0].DestBlendAlpha = D3D11_BLEND_INV_SRC_ALPHA;
            blend_desc.RenderTarget[0].BlendOpAlpha = D3D11_BLEND_OP_ADD;
            blend_desc.RenderTarget[0].RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8;
            let mut blend = None;
            device.CreateBlendState(&blend_desc, Some(&mut blend))?;

            let raster_desc = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                ScissorEnable: true.into(),
                DepthClipEnable: true.into(),
                ..Default::default()
            };
            let mut raster = None;
            device.CreateRasterizerState(&raster_desc, Some(&mut raster))?;

            let cb_desc = D3D11_BUFFER_DESC {
                ByteWidth: 16,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                ..Default::default()
            };
            let mut bg_cb = None;
            device.CreateBuffer(&cb_desc, None, Some(&mut bg_cb))?;

            Ok(Self {
                gui: gui::Gui::new(&device)?,
                device,
                context,
                vs: vs.ok_or_else(|| anyhow!("vs"))?,
                ps_bg: ps_bg.ok_or_else(|| anyhow!("ps_bg"))?,
                ps_bg_plain: ps_bg_plain.ok_or_else(|| anyhow!("ps_bg_plain"))?,
                layout: layout.ok_or_else(|| anyhow!("layout"))?,
                sampler: sampler.ok_or_else(|| anyhow!("sampler"))?,
                sampler_linear: sampler_linear.ok_or_else(|| anyhow!("sampler"))?,
                blend: blend.ok_or_else(|| anyhow!("blend"))?,
                raster: raster.ok_or_else(|| anyhow!("raster"))?,
                bg_cb: bg_cb.ok_or_else(|| anyhow!("cb"))?,
                targets: HashMap::new(),
                ns: String::new(),
                captures: HashMap::new(),
                gpu_views: HashMap::new(),
                shared: HashMap::new(),
                vbuf: None,
                swapchain: None,
                swapchain_wanted: false,
                wanted,
            })
        }
    }

    unsafe fn create_swapchain(&mut self, hwnd: HWND, width: u32, height: u32) -> Result<()> {
        // The buffers are at least 1x1; keep the stored size the same, so
        // resize() and the stale regions agree with what was made.
        let (width, height) = (width.max(1), height.max(1));
        let dxgi_device: IDXGIDevice = self.device.cast()?;
        let adapter = dxgi_device.GetAdapter()?;
        let factory: IDXGIFactory2 = adapter.GetParent()?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            // Keeps what is in the buffers, so a part can be redrawn.
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };
        let swapchain = factory.CreateSwapChainForHwnd(&self.device, hwnd, &desc, None, None)?;
        let buffer: ID3D11Texture2D = swapchain.GetBuffer(0)?;
        let mut rtv = None;
        self.device
            .CreateRenderTargetView(&buffer, None, Some(&mut rtv))?;
        self.swapchain = Some(SwapChain {
            swapchain,
            rtv,
            width,
            height,
            stale: [Region::whole((width, height)); 2],
            occluded: false,
        });
        self.swapchain_wanted = true;
        Ok(())
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    /// Why the GPU device stopped working, if it did (driver update or reset,
    /// GPU switch). Every draw fails after that until `rebuild`.
    pub fn device_lost(&self) -> Option<String> {
        unsafe { self.device.GetDeviceRemovedReason() }.err().map(|e| e.to_string())
    }

    /// A new device and swap chain in place of lost ones. Everything made with
    /// the old device (targets, textures, and images registered via `set_image`)
    /// is dropped, so the caller must re-register them (e.g. `wallpaper.forget`).
    pub fn rebuild(&mut self, hwnd: HWND, width: u32, height: u32) -> Result<()> {
        self.remake(hwnd, width, height, self.wanted, false)
    }

    /// Like `rebuild`, on the GPU `luid`: SteamVR's, which opens the overlays' textures
    /// only from a device on the GPU its headset is on. Images registered via `set_image`
    /// are dropped with the old device and must be re-registered by the caller.
    pub fn move_to(&mut self, hwnd: HWND, width: u32, height: u32, luid: LUID) -> Result<()> {
        self.remake(hwnd, width, height, Some(luid), true)
    }

    fn remake(&mut self, hwnd: HWND, width: u32, height: u32, wanted: Option<LUID>, require_wanted: bool) -> Result<()> {
        // Made first: if no device can be made, the old one is left as it was.
        let mut next = Self::without_window_on(wanted)?;
        if require_wanted {
            if let Some(target) = wanted {
                let got = next.adapter_luid().map(luid_u64);
                if got != Some(luid_u64(target)) {
                    // Remember the requested GPU for a future rebuild, without touching the current device.
                    self.wanted = Some(target);
                    return Err(anyhow!(
                        "requested GPU {:#x} unavailable (got {got:#x?})",
                        luid_u64(target)
                    ));
                }
            }
        }
        let want_swapchain = self.swapchain_wanted;
        // A window holds one flip-model swap chain: release the old one first.
        self.swapchain = None;
        self.targets.clear();
        self.shared.clear();
        self.captures.clear();
        self.gpu_views.clear();
        unsafe {
            self.context.ClearState();
            self.context.Flush();
            if want_swapchain {
                if let Err(e) = next.create_swapchain(hwnd, width, height) {
                    // The old device stays in use: try to give the window its swap chain back.
                    // Even if that fails too, swapchain_wanted stays true for the next retry.
                    if let Err(re) = self.create_swapchain(hwnd, width, height) {
                        log::warn!("no swap chain on the old GPU either: {re:#}");
                    }
                    return Err(e);
                }
            }
        }
        next.swapchain_wanted = want_swapchain;
        *self = next;
        Ok(())
    }

    /// Nothing was drawn at the last call because the window cannot be seen (covered, locked
    /// screen): what changed since is not in its buffers.
    pub fn desktop_occluded(&self) -> bool {
        self.swapchain.as_ref().is_some_and(|s| s.occluded)
    }

    pub fn has_swapchain(&self) -> bool {
        self.swapchain.is_some()
    }

    /// Creates the desktop window's swap chain on demand after it was released while hidden.
    pub fn ensure_swapchain(&mut self, hwnd: HWND, width: u32, height: u32) -> Result<()> {
        if self.swapchain.is_none() {
            unsafe { self.create_swapchain(hwnd, width, height)? };
        }
        Ok(())
    }

    /// Drops the desktop window's swap chain while the window is hidden in the tray.
    pub fn release_swapchain(&mut self) {
        self.swapchain_wanted = false;
        if self.swapchain.take().is_some() {
            unsafe {
                self.context.ClearState();
                self.context.Flush();
            }
        }
    }

    /// Drops all off-screen VR surface targets and cached capture textures/views.
    pub fn clear_targets(&mut self) {
        let had = !self.targets.is_empty() || !self.captures.is_empty() || !self.gpu_views.is_empty();
        self.targets.clear();
        self.shared.clear();
        self.captures.clear();
        self.gpu_views.clear();
        if had {
            unsafe {
                self.context.ClearState();
                self.context.Flush();
            }
        }
    }

    /// The GPU the device is on.
    pub fn adapter_luid(&self) -> Option<LUID> {
        unsafe { self.device.cast::<IDXGIDevice>().and_then(|d| d.GetAdapter()).and_then(|a| a.GetDesc()) }
            .ok()
            .map(|d| d.AdapterLuid)
    }

    /// The copy of a plugin's `picture` that SteamVR reads (as `Target::copy`), brought up to date.
    pub fn share_copy(&mut self, key: &str, picture: &ID3D11Texture2D) -> Result<ID3D11Texture2D> {
        let desc_of = |t: &ID3D11Texture2D| {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            unsafe { t.GetDesc(&mut d) };
            d
        };
        let from = desc_of(picture);
        let format = match from.Format {
            DXGI_FORMAT_R8G8B8A8_UNORM => DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
            DXGI_FORMAT_B8G8R8A8_UNORM => DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
            other => other,
        };
        let same = |t: &&ID3D11Texture2D| {
            let d = desc_of(t);
            (d.Width, d.Height, d.Format) == (from.Width, from.Height, format)
        };
        let kept = self.shared.get(key).filter(same).cloned();
        let copy = match &kept {
            Some(copy) => copy.clone(),
            None => {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: from.Width,
                    Height: from.Height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: format,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: D3D11_RESOURCE_MISC_SHARED.0 as u32,
                };
                let mut copy = None;
                unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut copy)) }
                    .with_context(|| format!("a copy of format {}", from.Format.0))?;
                copy.ok_or_else(|| anyhow!("plugin screen copy"))?
            }
        };
        unsafe {
            self.context.CopySubresourceRegion(&copy, 0, 0, 0, 0, picture, 0, None);
            self.context.Flush();
        }
        if kept.is_none() {
            self.wait_for_gpu()?;
            self.shared.insert(key.to_string(), copy.clone());
        }
        Ok(copy)
    }

    /// A plugin's screen is gone.
    pub fn drop_shared(&mut self, key: &str) {
        self.shared.remove(key);
    }

    /// Waits until the GPU has done what was asked of it (2 to 15 ms, as busy as the game keeps it).
    fn wait_for_gpu(&self) -> Result<()> {
        unsafe {
            let done = Owned::new(CreateEventW(None, false, false, None)?);
            self.device.cast::<IDXGIDevice2>()?.EnqueueSetEvent(*done)?;
            WaitForSingleObject(*done, 100);
        }
        Ok(())
    }

    /// The keys of the surfaces' pictures (targets) held.
    pub fn target_keys(&self) -> Vec<String> {
        self.targets.keys().cloned().collect()
    }

    /// What this renderer holds on the GPU, for the profile (`ASPRENA_PROFILE=1`):
    /// the total, then each target (`key wxh`), the CPU-picture textures, the views of
    /// captured textures and the GUI's pictures.
    pub fn usage(&self) -> String {
        let px_bytes = |w: u32, h: u32, b: u64| u64::from(w) * u64::from(h) * b;
        let mut targets: Vec<_> = self.targets.iter().map(|(k, t)| (k.as_str(), t.width, t.height)).collect();
        targets.sort();
        let t: u64 = targets.iter().map(|(_, w, h)| 2 * px_bytes(*w, *h, 4)).sum();
        let (sc_n, sc_b) = self
            .swapchain
            .as_ref()
            .map_or((0usize, 0u64), |sc| (2, px_bytes(sc.width, sc.height, 4) * 2));
        let c: u64 = self.captures.values().map(|c| px_bytes(c.width, c.height, 4)).sum();
        let g = self.gui.held();
        let vbuf_b = self.vbuf.as_ref().map_or(0u64, |(_, cap)| *cap as u64);
        let bufs_b = vbuf_b + g.points_bytes;
        let mut seen = std::collections::HashSet::with_capacity(self.gpu_views.len());
        let gv_b: u64 = self
            .gpu_views
            .values()
            .filter(|(tex, _)| seen.insert(tex.as_raw() as usize))
            .map(|(tex, _)| texture_bytes(tex))
            .sum();
        let owned = t + sc_b + c + g.atlas_bytes + g.images_bytes + bufs_b;
        let atlas_desc = match g.atlas_size {
            Some((w, h)) => format!("{w}x{h} {:.1} MB", g.atlas_bytes as f64 / 1048576.0),
            None => "none".to_string(),
        };
        let mut line = format!(
            "{:.1} MB owned: {} target(s) {:.1} MB, {} swapchain {:.1} MB, {} cpu picture(s) {:.1} MB, atlas {}, {} gui image(s) {:.1} MB, bufs {:.1} KB, {} capture view(s) ({:.1} MB refs);",
            owned as f64 / 1048576.0,
            targets.len(),
            t as f64 / 1048576.0,
            sc_n,
            sc_b as f64 / 1048576.0,
            self.captures.len(),
            c as f64 / 1048576.0,
            atlas_desc,
            g.images_count,
            g.images_bytes as f64 / 1048576.0,
            bufs_b as f64 / 1024.0,
            self.gpu_views.len(),
            gv_b as f64 / 1048576.0,
        );
        for (k, w, h) in targets {
            line.push_str(&format!(" {k} {w}x{h}"));
        }
        line
    }

    fn ensure_target(&mut self, key: &str, width: u32, height: u32) -> Result<()> {
        // The texture is at least 1x1; keep the stored size the same, as
        // create_swapchain does, so the two never disagree.
        let (width, height) = (width.max(1), height.max(1));
        let needs = self
            .targets
            .get(key)
            .map(|t| t.width != width || t.height != height)
            .unwrap_or(true);
        if !needs {
            return Ok(());
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        // A single mip: SteamVR samples the smaller ones of a shared texture, and left empty they
        // made a panel see-through, the more the smaller it looked.
        let copy = D3D11_TEXTURE2D_DESC {
            Format: DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
            MiscFlags: D3D11_RESOURCE_MISC_SHARED.0 as u32,
            ..desc
        };
        let make = |desc: &D3D11_TEXTURE2D_DESC| -> Result<ID3D11Texture2D> {
            let mut texture = None;
            unsafe { self.device.CreateTexture2D(desc, None, Some(&mut texture))? };
            texture.ok_or_else(|| anyhow!("overlay texture"))
        };
        let (texture, copy) = (make(&desc)?, make(&copy)?);
        let mut rtv = None;
        unsafe { self.device.CreateRenderTargetView(&texture, None, Some(&mut rtv))? };
        let rtv = rtv.ok_or_else(|| anyhow!("rtv"))?;
        self.targets.insert(key.to_string(), Target { texture, rtv, copy, width, height, drawn: false });
        Ok(())
    }

    fn capture_srv(
        &mut self,
        key: &str,
        image: &CaptureImage,
    ) -> Result<Option<(ID3D11ShaderResourceView, u32, u32)>> {
        match image {
            // Whichever way the capture comes now, the other way's cached
            // texture/view is let go instead of holding VRAM until remove().
            CaptureImage::None => {
                self.captures.remove(key);
                self.gpu_views.remove(key);
                Ok(None)
            }
            CaptureImage::Cpu {
                width,
                height,
                pixels,
                bgra,
            } => {
                self.gpu_views.remove(key);
                let (w, h) = (*width, *height);
                // Checked: a wrapping product would pass the length test and
                // hand D3D11 a pointer it reads past the end of.
                let needed = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4));
                let Some(pitch) = w.checked_mul(4).filter(|_| needed.is_some_and(|n| pixels.len() >= n)) else {
                    self.captures.remove(key);
                    return Ok(None);
                };
                if w == 0 || h == 0 {
                    self.captures.remove(key);
                    return Ok(None);
                }
                // Uploaded as it is (BGRA or RGBA, no copy): the hardware swizzles on sample,
                // and the background shader forces alpha to 1.
                let format = if *bgra {
                    DXGI_FORMAT_B8G8R8A8_UNORM
                } else {
                    DXGI_FORMAT_R8G8B8A8_UNORM
                };
                let data = pixels.as_ptr() as *const c_void;
                unsafe {
                    let recreate = self
                        .captures
                        .get(key)
                        .map(|t| t.width != w || t.height != h || t.format != format)
                        .unwrap_or(true);
                    if recreate {
                        let desc = D3D11_TEXTURE2D_DESC {
                            Width: w,
                            Height: h,
                            MipLevels: 1,
                            ArraySize: 1,
                            Format: format,
                            SampleDesc: DXGI_SAMPLE_DESC {
                                Count: 1,
                                Quality: 0,
                            },
                            Usage: D3D11_USAGE_DEFAULT,
                            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                            ..Default::default()
                        };
                        let init = D3D11_SUBRESOURCE_DATA {
                            pSysMem: data,
                            SysMemPitch: pitch,
                            SysMemSlicePitch: 0,
                        };
                        let mut texture = None;
                        self.device.CreateTexture2D(
                            &desc,
                            Some(&init as *const _),
                            Some(&mut texture),
                        )?;
                        let texture = texture.ok_or_else(|| anyhow!("capture texture"))?;
                        let mut srv = None;
                        self.device
                            .CreateShaderResourceView(&texture, None, Some(&mut srv))?;
                        self.captures.insert(
                            key.to_string(),
                            Capture {
                                texture,
                                srv: srv.ok_or_else(|| anyhow!("capture srv"))?,
                                width: w,
                                height: h,
                                format,
                            },
                        );
                    } else if let Some(t) = self.captures.get(key) {
                        self.context.UpdateSubresource(
                            &t.texture,
                            0,
                            None,
                            data,
                            pitch,
                            0,
                        );
                    }
                    let t = self.captures.get(key).unwrap();
                    Ok(Some((t.srv.clone(), w, h)))
                }
            }
            #[cfg(windows)]
            CaptureImage::Gpu {
                texture,
                width,
                height, ..
            } => unsafe {
                self.captures.remove(key);
                if *width == 0 || *height == 0 {
                    self.gpu_views.remove(key);
                    return Ok(None);
                }
                if let Some((t, srv)) = self.gpu_views.get(key) {
                    if t.as_raw() == texture.as_raw() {
                        return Ok(Some((srv.clone(), *width, *height)));
                    }
                }
                let mut srv = None;
                self.device
                    .CreateShaderResourceView(texture, None, Some(&mut srv))?;
                let srv = srv.ok_or_else(|| anyhow!("gpu capture srv"))?;
                self.gpu_views.insert(key.to_string(), (texture.clone(), srv.clone()));
                Ok(Some((srv, *width, *height)))
            },
        }
    }

    /// Everything drawn next goes to `rtv`, with all of it in the scissor.
    unsafe fn bind_target(&self, rtv: &ID3D11RenderTargetView, width: u32, height: u32) {
        self.context
            .OMSetRenderTargets(Some(&[Some(rtv.clone())]), None::<&ID3D11DepthStencilView>);
        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: width as f32,
            Height: height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        self.context.RSSetViewports(Some(&[vp]));
        self.context.RSSetScissorRects(Some(&[RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        }]));
        self.context.RSSetState(&self.raster);
        self.context.OMSetBlendState(&self.blend, None, 0xffffffff);
    }

    /// The picture of a window, from `bg.top` pixels down.
    unsafe fn draw_background(&mut self, bg: &Background, height: u32) -> Result<()> {
        let bg_key = format!("{}#bg", self.ns);
        if let Some((srv, cw, ch)) = self.capture_srv(&bg_key, bg.image)? {
            let top = 1.0 - 2.0 * (bg.top / height.max(1) as f32).clamp(0.0, 0.9);
            let [u0, v0, u1, v1] = bg.crop;
            let vx = |x: f32, y: f32, u: f32, vv: f32| GpuVertex {
                pos: [x, y],
                uv: [u, vv],
                color: 0xffff_ffff,
            };
            let v = [
                vx(-1.0, -1.0, u0, v1),
                vx(-1.0, top, u0, v0),
                vx(1.0, top, u1, v0),
                vx(1.0, top, u1, v0),
                vx(1.0, -1.0, u1, v1),
                vx(-1.0, -1.0, u0, v1),
            ];
            let vb = self.upload(as_bytes(&v))?;
            self.context.IASetInputLayout(&self.layout);
            self.context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.context.IASetVertexBuffers(
                0,
                1,
                Some(&[Some(vb)] as *const _),
                Some(&[VERTEX_STRIDE] as *const _),
                Some(&[0u32] as *const _),
            );
            let sharpness = bg.sharpness.clamp(0.0, 1.0);
            self.context.VSSetShader(&self.vs, None);
            self.context.PSSetShader(
                if sharpness > 0.0 { &self.ps_bg } else { &self.ps_bg_plain },
                None,
            );
            self.context.PSSetShaderResources(0, Some(&[Some(srv)]));
            self.context
                .PSSetSamplers(0, Some(&[Some(if bg.smooth { self.sampler_linear.clone() } else { self.sampler.clone() })]));
            // Constant buffer
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(
                &self.bg_cb,
                0,
                D3D11_MAP_WRITE_DISCARD,
                0,
                Some(&mut mapped),
            )?;
            let params: [f32; 4] = [
                bg.brightness.max(0.1),
                sharpness,
                1.0 / cw.max(1) as f32,
                1.0 / ch.max(1) as f32,
            ];
            std::ptr::copy_nonoverlapping(params.as_ptr(), mapped.pData as *mut f32, 4);
            self.context.Unmap(&self.bg_cb, 0);
            self.context
                .PSSetConstantBuffers(0, Some(&[Some(self.bg_cb.clone())]));
            self.context.Draw(6, 0);
        }
        Ok(())
    }

    /// Writes `data` into the reused vertex buffer, growing it when it is too small, and
    /// returns the buffer.
    unsafe fn upload(&mut self, data: &[u8]) -> Result<ID3D11Buffer> {
        if self.vbuf.as_ref().map_or(true, |(_, cap)| *cap < data.len()) {
            let cap = data.len().max(16 * 1024).next_power_of_two();
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: u32::try_from(cap).map_err(|_| anyhow!("buffer too large"))?,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                ..Default::default()
            };
            let mut buffer = None;
            self.device.CreateBuffer(&desc, None, Some(&mut buffer))?;
            self.vbuf = Some((buffer.ok_or_else(|| anyhow!("buffer"))?, cap));
        }
        let buffer = self.vbuf.as_ref().unwrap().0.clone();
        write_buffer(&self.context, &buffer, data)?;
        Ok(buffer)
    }

    /// The buffer to draw the window into.
    fn backbuffer(&mut self) -> Result<ID3D11RenderTargetView> {
        let sc = self.swapchain.as_mut().ok_or_else(|| anyhow!("no swap chain"))?;
        if sc.rtv.is_none() {
            unsafe {
                let buffer: ID3D11Texture2D = sc.swapchain.GetBuffer(0)?;
                self.device
                    .CreateRenderTargetView(&buffer, None, Some(&mut sc.rtv))?;
            }
        }
        sc.rtv.clone().ok_or_else(|| anyhow!("rtv"))
    }

    /// Checks whether an occluded swap chain can present again without drawing.
    fn test_present(&self) -> PresentOutcome {
        let Some(sc) = &self.swapchain else {
            return PresentOutcome::Skipped(S_OK);
        };
        classify_present(unsafe { sc.swapchain.Present(0, DXGI_PRESENT_TEST) })
    }

    /// Shows the buffer drawn last.
    fn show_backbuffer(&mut self) -> PresentOutcome {
        let Some(sc) = &mut self.swapchain else {
            return PresentOutcome::Skipped(S_OK);
        };
        // Never wait for the desktop monitors vsync: this loop also drives VR.
        let hr = unsafe { sc.swapchain.Present(0, DXGI_PRESENT(0)) };
        // Flip-model swapchains rotate their back buffer on Present. Unbind and
        // drop the RTV so the context holds no reference to the rotated buffer.
        unsafe {
            self.context
                .OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
        }
        sc.rtv = None;
        classify_present(hr)
    }
}

impl SurfaceRenderer for D3d11Renderer {
    fn render_gui(&mut self, key: &str, frame: &GuiFrame, atlas: &mut Atlas) -> Result<()> {
        self.render_gui_target(key, frame, atlas)
    }

    fn set_image(&mut self, id: u64, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
        self.gui.set_image(&self.device, id, width, height, rgba)
    }

    fn remove_image(&mut self, id: u64) {
        self.gui.remove_image(id);
    }

    fn texture(&self, key: &str) -> Option<RenderTexture> {
        self.targets
            .get(key)
            .map(|t| RenderTexture::D3d11(t.copy.clone()))
    }

    fn remove(&mut self, key: &str) {
        let mut removed = self.targets.remove(key).is_some();
        let bg = format!("{key}#bg");
        removed |= self.captures.remove(&bg).is_some();
        removed |= self.gpu_views.remove(&bg).is_some();
        if removed {
            // The context may still hold the RTV/SRV just removed; drop
            // its references now, as clear_targets() does, instead of
            // keeping the VRAM until the next draw binds something else.
            unsafe {
                self.context.ClearState();
                self.context.Flush();
            }
        }
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        unsafe {
            if let Some(sc) = &mut self.swapchain {
                if sc.width == width && sc.height == height {
                    return Ok(());
                }
                sc.rtv = None;
                // Release the context's RTV reference before ResizeBuffers.
                self.context
                    .OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
                self.context.Flush();
                sc.swapchain.ResizeBuffers(
                    0,
                    width,
                    height,
                    DXGI_FORMAT_UNKNOWN,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )?;
                sc.width = width;
                sc.height = height;
                sc.stale = [Region::whole((width, height)); 2];
                let buffer: ID3D11Texture2D = sc.swapchain.GetBuffer(0)?;
                let mut rtv = None;
                self.device
                    .CreateRenderTargetView(&buffer, None, Some(&mut rtv))?;
                sc.rtv = rtv;
            }
        }
        Ok(())
    }
}
