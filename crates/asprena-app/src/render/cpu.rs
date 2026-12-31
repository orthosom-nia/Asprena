use std::collections::HashMap;
use std::sync::Arc;

use asprena_gui::{Atlas, Region};

use super::cpu_gui::CpuGui;
use super::{GuiFrame, RenderTexture, SurfaceRenderer};

#[derive(Default)]
pub struct CpuRenderer {
    outputs: HashMap<String, RenderTexture>,
    gui: CpuGui,
}

impl CpuRenderer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn render_rgba(&self, key: &str) -> Option<(u32, u32, Vec<u8>)> {
        match self.outputs.get(key) {
            Some(RenderTexture::Cpu {
                width,
                height,
                pixels,
            }) => Some((*width, *height, (**pixels).clone())),
            _ => None,
        }
    }
}

impl SurfaceRenderer for CpuRenderer {
    fn render_gui(&mut self, key: &str, frame: &GuiFrame, atlas: &mut Atlas) -> anyhow::Result<()> {
        let (w, h) = frame.size;
        let whole = Region::whole(frame.size);
        let (mut pixels, changed) = match self.outputs.remove(key) {
            Some(RenderTexture::Cpu { width, height, pixels }) if (width, height) == (w, h) => (pixels, frame.changed.unwrap_or(whole)),
            _ => {
                let bytes = (w as usize)
                    .checked_mul(h as usize)
                    .and_then(|n| n.checked_mul(4))
                    .ok_or_else(|| anyhow::anyhow!("surface size overflow: {w}x{h}"))?;
                (Arc::new(vec![0; bytes]), whole)
            }
        };
        for part in changed.rects() {
            self.gui.draw(frame, *part, atlas, Arc::<Vec<u8>>::make_mut(&mut pixels));
        }
        self.outputs.insert(key.to_string(), RenderTexture::Cpu { width: w, height: h, pixels });
        Ok(())
    }

    fn set_image(&mut self, id: u64, width: u32, height: u32, rgba: &[u8]) -> anyhow::Result<()> {
        self.gui.set_image(id, width, height, rgba)
    }

    fn remove_image(&mut self, id: u64) {
        self.gui.remove_image(id);
    }

    fn texture(&self, key: &str) -> Option<RenderTexture> {
        self.outputs.get(key).cloned()
    }

    fn remove(&mut self, key: &str) {
        self.outputs.remove(key);
    }

    fn resize(&mut self, _width: u32, _height: u32) -> anyhow::Result<()> {
        Ok(())
    }
}

impl Default for RenderTexture {
    fn default() -> Self {
        RenderTexture::Cpu {
            width: 1,
            height: 1,
            pixels: Arc::new(vec![0, 0, 0, 0]),
        }
    }
}

impl std::fmt::Debug for RenderTexture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RenderTexture({})", self.size().0)
    }
}

#[cfg(test)]
mod tests {
    use asprena_gui::{Color, DrawList};

    use super::*;

    #[test]
    fn render_gui_rejects_overflowing_size() {
        // (1<<31)^2 * 4 wraps to 0 in usize (release): it used to allocate nothing.
        let mut renderer = CpuRenderer::new();
        let list = DrawList::default();
        let mut atlas = Atlas::new(64, 64, 64);
        let frame = GuiFrame {
            size: (1 << 31, 1 << 31),
            pixels_per_point: 1.0,
            list: &list,
            changed: None,
            clear: Color::TRANSPARENT,
            background: None,
        };
        assert!(renderer.render_gui("test", &frame, &mut atlas).is_err());
    }
}
