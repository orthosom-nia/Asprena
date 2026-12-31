//! The laser texture: a soft beam that fades towards the far end.

use asprena_gui::{xy, Color, Corners, Gui, Layer, Rect, Shape};

use crate::state::{AppState, SurfaceId};

const NEAR: [u8; 4] = [235, 240, 255, 235];
const FAR: [u8; 4] = [40, 44, 52, 50];

pub fn laser(g: &mut Gui, _: &mut AppState, _: SurfaceId) {
    let (r, ppp) = (g.screen, g.pixels_per_point());
    let [near, far] = [NEAR, FAR].map(|[r, g, b, a]| Color::premultiplied(r, g, b, a));
    let none = Color::TRANSPARENT;
    // Two strips that meet between two pixels, so the beam is brightest in the middle.
    let middle = (r.middle().y * ppp).round() / ppp;
    let p = &mut g.part("laser", Layer::MAIN, r);
    for (top, bottom, colors) in [(r.top, middle, [none, none, near, far]), (middle, r.bottom, [near, far, none, none])] {
        let rect = Rect::corners(xy(r.left, top), xy(r.right, bottom));
        p.paint(Shape::Gradient { rect, rounding: Corners::SQUARE, colors });
    }
}
