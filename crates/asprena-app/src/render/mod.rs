pub mod cpu;
mod cpu_gui;
#[cfg(windows)]
pub mod d3d11;
#[cfg(windows)]
pub mod dwrite;

use std::sync::Arc;

use asprena_gui::{Atlas, Color, DrawList, Region};

#[derive(Clone, Debug)]
pub enum CaptureImage {
    Cpu {
        width: u32,
        height: u32,
        pixels: Arc<Vec<u8>>,
        bgra: bool,
    },
    #[cfg(windows)]
    Gpu {
        texture: windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
        width: u32,
        height: u32,
        /// See `CaptureFrame`.
        changed: Option<asprena_gui::PixelRect>,
    },
    None,
}

impl CaptureImage {
    pub fn size(&self) -> (u32, u32) {
        match self {
            Self::Cpu { width, height, .. } => (*width, *height),
            #[cfg(windows)]
            Self::Gpu { width, height, .. } => (*width, *height),
            Self::None => (0, 0),
        }
    }
    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
}

/// A window's picture under a panel's GUI.
#[derive(Clone, Copy)]
pub struct Background<'a> {
    pub image: &'a CaptureImage,
    /// Normalized source rectangle (u0, v0, u1, v1) used for panel crop.
    pub crop: [f32; 4],
    pub brightness: f32,
    pub sharpness: f32,
    /// Pixels at the top reserved for the title bar; the capture is drawn below.
    pub top: f32,
    /// Scale the capture with bilinear filtering (panel "antialiasing");
    /// otherwise nearest pixel.
    pub smooth: bool,
}

/// A picture of a screen.
pub struct GuiFrame<'a> {
    /// In pixels.
    pub size: (u32, u32),
    pub pixels_per_point: f32,
    /// Always the whole screen, also when only a part is drawn.
    pub list: &'a DrawList,
    /// What changed since the last frame of this surface; None for everything. The rest
    /// keeps its pixels. The renderer draws everything by itself when they are gone (new
    /// surface, new size, lost device, failed draw).
    pub changed: Option<Region>,
    pub clear: Color,
    pub background: Option<Background<'a>>,
}

#[derive(Clone)]
pub enum RenderTexture {
    Cpu {
        width: u32,
        height: u32,
        pixels: Arc<Vec<u8>>,
    },
    #[cfg(windows)]
    D3d11(windows::Win32::Graphics::Direct3D11::ID3D11Texture2D),
}

impl RenderTexture {
    pub fn size(&self) -> (u32, u32) {
        match self {
            Self::Cpu { width, height, .. } => (*width, *height),
            #[cfg(windows)]
            Self::D3d11(_) => (0, 0),
        }
    }
}

pub trait SurfaceRenderer {
    /// Draws a screen. `atlas` is the one its texts were laid out with.
    fn render_gui(&mut self, key: &str, frame: &GuiFrame, atlas: &mut Atlas) -> anyhow::Result<()>;
    /// The picture drawn for `Texture::Image(id)`: RGBA, premultiplied.
    /// Dropped if the GPU device is rebuilt or moved; callers must re-register it.
    fn set_image(&mut self, id: u64, width: u32, height: u32, rgba: &[u8]) -> anyhow::Result<()>;
    fn remove_image(&mut self, id: u64);
    fn texture(&self, key: &str) -> Option<RenderTexture>;
    fn remove(&mut self, key: &str);
    fn resize(&mut self, width: u32, height: u32) -> anyhow::Result<()>;
}
