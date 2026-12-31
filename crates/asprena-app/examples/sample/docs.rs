//! Pictures for the documents.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use asprena_app::render::CaptureImage;
use asprena_app::state::{AppState, SurfaceId};
use asprena_app::ui::own;
use asprena_core::config::AppPaths;

#[path = "draw.rs"]
pub mod draw;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Paths as a default install shows them (see the README), so the pictures carry
/// no folder of the machine they were made on.
pub fn paths() -> AppPaths {
    AppPaths {
        config_dir: PathBuf::from(r"%APPDATA%\Asprena"),
        data_dir: PathBuf::from(r"%LOCALAPPDATA%\Asprena"),
        log_dir: PathBuf::from(r"%LOCALAPPDATA%\Asprena\logs"),
        plugin_dir: PathBuf::from(r"%APPDATA%\Asprena\plugins"),
        assets_dir: root().join("assets"),
        portable: false,
        exe_dir: PathBuf::from(r"C:\Program Files\Asprena"),
    }
}

/// Writes docs/`name`.png: the screen over a dark picture.
pub fn save(name: &str, id: SurfaceId, (w, h): (u32, u32), ppp: f32, state: AppState) -> anyhow::Result<()> {
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (x, y) = (x as f32 / w as f32, y as f32 / h as f32);
            pixels.extend([22.0 + 18.0 * y, 28.0 + 22.0 * (1.0 - x), 42.0 + 36.0 * (1.0 - y), 255.0].map(|v| v as u8));
        }
    }
    let behind = CaptureImage::Cpu { width: w, height: h, pixels: Arc::new(pixels), bgra: false };
    let screen = own::screen(id).ok_or_else(|| anyhow::anyhow!("{name}: no screen"))?;
    let drawn = draw::draw(id, screen, (w, h), ppp, state, &behind)?;
    asprena_app::imaging::save_png(&root().join("docs").join(format!("{name}.png")), w, h, &drawn)?;
    println!("wrote docs/{name}.png");
    Ok(())
}
