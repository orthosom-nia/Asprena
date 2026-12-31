//! The wallpaper (appearance.wallpaper, no parallax): drawn behind the wrist menu's cards
//! (the whole picture in each) and in a panel whose capture is not live.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use asprena_gui::{xy, Color, Corners, Gui, Part, Rect, Shape, Xy};

use crate::render::SurfaceRenderer;
use crate::state::AppState;

#[derive(Clone)]
struct Image {
    size: [usize; 2],
    /// RGBA, premultiplied.
    pixels: Vec<u8>,
}

/// A decode's result, once the thread is done (inner None: it failed).
type Done = Arc<Mutex<Option<Option<Image>>>>;

/// The decode under way (held only by the screens waiting for it).
static CURRENT: Mutex<Option<(String, std::sync::Weak<Mutex<Option<Option<Image>>>>)>> = Mutex::new(None);

/// Starts reading the picture on a thread of its own. Screens that want the same one
/// meanwhile share it. None: there is no thread to be had.
fn decode(path: &str) -> Option<Done> {
    let mut current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(done) = current.as_ref().filter(|(p, _)| p == path).and_then(|(_, w)| w.upgrade()) {
        return Some(done);
    }
    let done: Done = Arc::default();
    *current = Some((path.to_string(), Arc::downgrade(&done)));
    drop(current);
    let (path, out) = (path.to_string(), done.clone());
    let spawned = std::thread::Builder::new().name("wallpaper".into()).spawn(move || {
        let img = load(&path);
        *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(img);
    });
    if let Err(e) = spawned {
        log::warn!("wallpaper: {e}");
        return None;
    }
    Some(done)
}

/// The wallpaper of all screens: the renderer holds it once for all of them.
#[derive(Clone, Default)]
pub struct Shared {
    path: String,
    picture: Picture,
    /// Pictures the renderer can drop.
    gone: Vec<u64>,
}

#[derive(Clone, Default)]
enum Picture {
    #[default]
    None,
    Loading(Done),
    /// `pixels` until the renderer has them.
    Ready { number: u64, size: [usize; 2], pixels: Option<Vec<u8>> },
}

impl Shared {
    fn set(&mut self, picture: Picture) {
        if let Picture::Ready { number, pixels: None, .. } = std::mem::replace(&mut self.picture, picture) {
            self.gone.push(number);
        }
    }

    /// Before a screen that may show it is drawn.
    pub fn upload(&mut self, renderer: &mut dyn SurfaceRenderer) {
        self.gone.drain(..).for_each(|n| renderer.remove_image(n));
        if let Picture::Ready { number, size, pixels } = &mut self.picture {
            if let Some(rgba) = pixels.take() {
                if let Err(e) = renderer.set_image(*number, size[0] as u32, size[1] as u32, &rgba) {
                    log::warn!("wallpaper: {e}");
                }
            }
        }
    }

    /// The renderer lost its pictures (a new device): reads the file again.
    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

/// The wallpaper as a screen shows it.
pub struct Shown {
    number: u64,
    size: [usize; 2],
    dim: f32,
    zoom: f32,
    /// Which part shows when cropped (0..1 each way, 0.5 = centre).
    focus: Xy,
}

/// None: there is none, or not yet. A file that fails to load is not retried until the path
/// changes.
pub fn shown(g: &mut Gui, state: &mut AppState) -> Option<Shown> {
    static NUMBER: AtomicU64 = AtomicU64::new(1);
    let (a, w) = (&state.cfg.appearance, &mut state.wallpaper);
    if w.path != a.wallpaper {
        w.path.clone_from(&a.wallpaper);
        let loading = (!a.wallpaper.is_empty()).then(|| decode(&a.wallpaper)).flatten();
        w.set(loading.map_or(Picture::None, Picture::Loading));
    }
    if let Picture::Loading(done) = &w.picture {
        let result = done.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match result {
            Some(Some(img)) => {
                let number = NUMBER.fetch_add(1, Ordering::Relaxed);
                w.set(Picture::Ready { number, size: img.size, pixels: Some(img.pixels) });
            }
            Some(None) => w.set(Picture::None),
            // Looked at again shortly (the thread can't wake this drawing).
            None => g.request_repaint_after(0.1),
        }
    }
    let Picture::Ready { number, size, .. } = w.picture else {
        return None;
    };
    Some(Shown {
        number,
        size,
        dim: a.wallpaper_dim.clamp(0.0, 0.95),
        zoom: a.wallpaper_zoom.clamp(1.0, 4.0),
        focus: xy(a.wallpaper_x.clamp(0.0, 1.0), a.wallpaper_y.clamp(0.0, 1.0)),
    })
}

impl Shown {
    /// Fills `r` with the picture, cropped to its shape. Then lays the card colour `under` over
    /// it as much as the "dimming" setting says, so text stays readable in both themes.
    pub fn paint(&self, p: &mut Part, r: Rect, rounding: Corners, under: Color) {
        let uv = cover_uv(r, self.size, self.zoom, self.focus);
        p.paint(Shape::Image { rect: r, rounding, image: self.number, uv, tint: Color::WHITE });
        if self.dim > 0.0 {
            p.paint(Shape::rect_filled(r, rounding, under.times(self.dim)));
        }
    }
}

/// The image, at most 1024 px on its long side.
fn load(path: &str) -> Option<Image> {
    // Only local files: a network path (which a shared profile can carry) would make
    // Windows sign in to that computer and could stall drawing while it answers.
    let p = path.replace('/', "\\");
    if p.starts_with("\\\\") {
        log::warn!("wallpaper {path}: network paths are not opened");
        return None;
    }
    // Limits, so a huge picture can't stall drawing or take a lot of memory.
    if std::fs::metadata(&p).map(|m| m.len() > 50 << 20).unwrap_or(false) {
        log::warn!("wallpaper {path}: file larger than 50 MB");
        return None;
    }
    #[cfg(windows)]
    {
        let limits = crate::imaging::Limits { max_side: 16384, max_bytes: 512 << 20 };
        match crate::imaging::decode_file(std::path::Path::new(&p), limits, crate::imaging::Fit::Shrink(1024, 1024)) {
            Ok(img) => Some(Image {
                size: [img.width as usize, img.height as usize],
                pixels: img.rgba.chunks_exact(4).flat_map(|p| Color::rgba(p[0], p[1], p[2], p[3]).0).collect(),
            }),
            Err(e) => {
                log::warn!("wallpaper {path}: {e}");
                None
            }
        }
    }
    #[cfg(not(windows))]
    {
        log::warn!("wallpaper {path}: pictures are read only on Windows");
        None
    }
}

/// The part of the image (in uv) that covers `r`: cropped to `r`'s shape and zoomed in,
/// placed by `focus` (0 = left / top edge, 0.5 = centre, 1 = right / bottom edge).
pub fn cover_uv(r: Rect, image: [usize; 2], zoom: f32, focus: Xy) -> Rect {
    let ra = r.width() / r.height().max(1.0);
    let ia = image[0] as f32 / image[1].max(1) as f32;
    let (w, h) = if ia > ra { (ra / ia, 1.0) } else { (1.0, ia / ra) };
    let zoom = zoom.max(1.0);
    let size = xy(w / zoom, h / zoom);
    let min = xy((1.0 - size.x) * focus.x.clamp(0.0, 1.0), (1.0 - size.y) * focus.y.clamp(0.0, 1.0));
    Rect::new(min, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: Xy = xy(0.5, 0.5);

    #[test]
    fn focus_picks_the_part_that_shows() {
        // A tall image on a wide card: only 1/8 of its height shows.
        let top = cover_uv(rect(400.0, 100.0), [100, 200], 1.0, xy(0.5, 0.0));
        assert!(top.top.abs() < 1e-6 && (top.bottom - 0.125).abs() < 1e-6);
        let bottom = cover_uv(rect(400.0, 100.0), [100, 200], 1.0, xy(0.5, 1.0));
        assert!((bottom.bottom - 1.0).abs() < 1e-6);
        let centre = cover_uv(rect(400.0, 100.0), [100, 200], 1.0, C);
        assert!((centre.middle().y - 0.5).abs() < 1e-6);
        // Zoomed in, the focus also moves sideways; it never leaves the image.
        let right = cover_uv(rect(200.0, 200.0), [200, 200], 2.0, xy(1.0, 0.0));
        assert!((right.right - 1.0).abs() < 1e-6 && right.top.abs() < 1e-6);
    }

    fn rect(w: f32, h: f32) -> Rect {
        Rect::new(xy(0.0, 0.0), xy(w, h))
    }

    #[test]
    fn wide_image_on_tall_card_is_cropped_left_and_right() {
        let uv = cover_uv(rect(100.0, 200.0), [400, 200], 1.0, C);
        assert!((uv.height() - 1.0).abs() < 1e-6);
        assert!((uv.width() - 0.25).abs() < 1e-6);
        assert!((uv.middle().x - 0.5).abs() < 1e-6);
    }

    #[test]
    fn tall_image_on_wide_card_is_cropped_top_and_bottom() {
        let uv = cover_uv(rect(400.0, 100.0), [100, 200], 1.0, C);
        assert!((uv.width() - 1.0).abs() < 1e-6);
        assert!((uv.height() - 0.125).abs() < 1e-6);
    }

    #[test]
    fn zoom_shows_a_smaller_part_and_never_less_than_the_whole() {
        let uv = cover_uv(rect(200.0, 200.0), [200, 200], 2.0, C);
        assert!((uv.width() - 0.5).abs() < 1e-6 && (uv.height() - 0.5).abs() < 1e-6);
        let uv = cover_uv(rect(200.0, 200.0), [200, 200], 0.5, C);
        assert!((uv.width() - 1.0).abs() < 1e-6);
    }
}
