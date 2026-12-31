//! Draws a screen without a GPU and without SteamVR, as it looks once it has settled.

use asprena_app::render::cpu::CpuRenderer;
use asprena_app::render::dwrite::DirectWrite;
use asprena_app::render::{Background, CaptureImage, SurfaceRenderer};
use asprena_app::state::{AppState, SurfaceId};
use asprena_app::ui::own::{Own, Screen};
use asprena_gui::{Color, Text};

/// Some screens measure first, some fade in.
const FRAMES: u32 = 30;

/// RGBA, premultiplied. `behind`: what a panel shows.
pub fn draw(id: SurfaceId, screen: Screen, size: (u32, u32), ppp: f32, mut state: AppState, behind: &CaptureImage) -> anyhow::Result<Vec<u8>> {
    let mut own = Own::new(id, screen, Text::shared(DirectWrite::new()?));
    let mut r = CpuRenderer::new();
    let behind = Background { image: behind, crop: [0.0, 0.0, 1.0, 1.0], brightness: 1.0, sharpness: 0.0, top: 0.0, smooth: false };
    for i in 0..FRAMES {
        if !state.cfg.appearance.wallpaper.is_empty() {
            // It is read on another thread.
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        own.build(&mut state, size, ppp, id != SurfaceId::Keyboard, Vec::new(), &[], f64::from(i) / 60.0);
        state.wallpaper.upload(&mut r);
        own.draw("", true, size, ppp, Color::TRANSPARENT, Some((0, behind)), |f, atlas| r.render_gui("", f, atlas))?;
    }
    Ok(r.render_rgba("").map(|(_, _, pixels)| pixels).unwrap_or_default())
}
