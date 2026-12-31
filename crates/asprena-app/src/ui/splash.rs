//! What shows for a moment when SteamVR starts: a picture of the icon and the name
//! (assets/icons/splash.png, drawn by tools/make-splash.ps1).
use asprena_gui::{xy, Color, Corners, Gui, Layer, Rect, Shape, Xy};

use crate::state::{AppState, SurfaceId};

/// Of the picture.
pub const SIZE: (u32, u32) = (960, 280);
/// Its number at the renderer (wallpapers count from 1).
pub const IMAGE: u64 = u64::MAX;

pub fn splash(g: &mut Gui, _: &mut AppState, _: SurfaceId) {
    let screen = g.screen;
    let uv = Rect::new(Xy::ZERO, xy(1.0, 1.0));
    g.part("splash", Layer::MAIN, screen).paint(Shape::Image { rect: screen, rounding: Corners::all(0.0), image: IMAGE, uv, tint: Color::WHITE });
}

/// RGBA, premultiplied.
#[cfg(windows)]
pub fn picture(assets: &std::path::Path) -> anyhow::Result<Vec<u8>> {
    use crate::imaging::{decode_file, Fit, Limits};
    let limits = Limits { max_side: 4096, max_bytes: 64 << 20 };
    let img = decode_file(&assets.join("icons/splash.png"), limits, Fit::Exact(SIZE.0, SIZE.1)).map_err(anyhow::Error::msg)?;
    Ok(img.rgba.chunks_exact(4).flat_map(|p| Color::rgba(p[0], p[1], p[2], p[3]).0).collect())
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn the_picture_is_there() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let pixels = super::picture(&assets).unwrap();
        assert_eq!(pixels.len(), (super::SIZE.0 * super::SIZE.1 * 4) as usize);
        // Clear at the corners, the card in the middle.
        let middle = (super::SIZE.1 / 2 * super::SIZE.0 + super::SIZE.0 / 2) as usize * 4;
        assert_eq!((pixels[3], pixels[middle + 3]), (0, 255));
    }
}
