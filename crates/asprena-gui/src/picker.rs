//! The choice of a colour: a button filled with it that opens a panel. In there it is a hue, a
//! saturation and a brightness.

use crate::answer::{Edited, React};
use crate::color::Color;
use crate::draw::{Corners, Shape, Stroke};
use crate::geom::{xy, Rect, Xy};
use crate::number::{number, Number};
use crate::part::{filled, Part};

const SQUARE: Xy = xy(256.0, 168.0);
const STRIP: Xy = xy(256.0, 26.0);
const COMPARED: f32 = 48.0;
/// Half the size of what marks the place in the square and on the strip.
const MARK: Xy = xy(9.0, 9.0);
const MARK_ON_STRIP: Xy = xy(4.0, 11.0);

/// Hue, saturation, brightness, each from 0 to 1.
type Hsv = [f32; 3];

/// Kept of a panel. A gray has no hue and black no saturation, but the user chose some.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Picked {
    hsv: Hsv,
    /// The colour that gave.
    made: Color,
    /// When it was opened.
    before: Color,
    open: bool,
}

/// The red, green and blue of a hue.
fn pure(h: f32) -> [f32; 3] {
    [0.0, 1.0 / 3.0, 2.0 / 3.0].map(|full| {
        let d = (h - full).rem_euclid(1.0);
        (2.0 - 6.0 * d.min(1.0 - d)).clamp(0.0, 1.0)
    })
}

fn color_of([h, s, v]: Hsv) -> Color {
    let [r, g, b] = pure(h).map(|c| (v * (1.0 - s * (1.0 - c)) * 255.0).round() as u8);
    Color::rgb(r, g, b)
}

fn hsv_of(c: Color) -> Hsv {
    let [r, g, b, _] = c.0.map(|v| f32::from(v) / 255.0);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let range = most - least;
    let sixths = match () {
        _ if range == 0.0 => 0.0,
        _ if r == most => (g - b) / range,
        _ if g == most => 2.0 + (b - r) / range,
        _ => 4.0 + (r - g) / range,
    };
    [(sixths / 6.0).rem_euclid(1.0), if most > 0.0 { range / most } else { 0.0 }, most]
}

/// Changes an opaque colour.
pub fn color_choice(p: &mut Part, color: &mut Color) -> Edited {
    let r = p.widget(p.gaps.least, React::Click).1;
    let (panel, before) = (r.id.with("list"), *color);
    if r.clicked {
        p.gui.toggle_popup(panel);
    }
    let mut m = p.gui.kept.pickers.get(&r.id).copied().unwrap_or_default();
    // The app may open it as well.
    let open = p.gui.is_popup_open(panel);
    if open && !m.open {
        m.before = *color;
    }
    m.open = open;
    if m.made != *color {
        (m.hsv, m.made) = (hsv_of(*color), *color);
    }
    let picked = p.popup(panel, &r, true, |p| {
        p.one_row = true;
        pick(p, &mut m);
    });
    if picked.is_some() {
        *color = m.made;
    }
    p.gui.kept.pickers.insert(r.id, m);
    let looks = p.gui.looks;
    let line = looks.of_owner(&r, p.gui.is_popup_open(panel)).line;
    p.paint(filled(r.rect, looks.round(), *color, line));
    Edited { changed: *color != before, answer: r }
}

fn pick(p: &mut Part, m: &mut Picked) {
    // What was changed is painted in this build already, so all is placed and asked first.
    let (square, in_square) = p.widget(SQUARE, React::Drag);
    let (strip, on_strip) = p.widget(STRIP, React::Drag);
    let across = |at: Xy, r: Rect| (at.x - r.left) / r.width();
    if let Some(at) = in_square.at {
        m.hsv[1] = across(at, square).clamp(0.0, 1.0);
        m.hsv[2] = ((square.bottom - at.y) / square.height()).clamp(0.0, 1.0);
    }
    if let Some(at) = on_strip.at {
        m.hsv[0] = across(at, strip).clamp(0.0, 0.9999);
    }
    if in_square.at.or(on_strip.at).is_some() {
        m.made = color_of(m.hsv);
    }
    let compared = p.row(|p| {
        let (at, r) = p.widget(xy(COMPARED, p.gaps.least.y), React::Click);
        if r.clicked && m.made != m.before {
            (m.hsv, m.made) = (hsv_of(m.before), m.before);
        }
        p.gaps.padding.x = 6.0;
        let mut c = m.made;
        for (byte, prefix) in c.0.iter_mut().zip(["R ", "G ", "B "]) {
            number(p, byte, Number { prefix, ..Number::of(0..=255_u8) });
        }
        if c != m.made {
            let [h, ..] = m.hsv;
            (m.hsv, m.made) = (hsv_of(c), c);
            if m.hsv[1] == 0.0 {
                m.hsv[0] = h;
            }
        }
        Some((at, p.gui.looks.of(&r).line))
    });

    let (round, [h, s, v]) = (p.gui.looks.rounding, m.hsv);
    let full = color_of([h, 1.0, 1.0]);
    p.paint(Shape::Gradient { rect: square, rounding: Corners::all(round), colors: [Color::WHITE, full, Color::BLACK, Color::BLACK] });
    let inside = square.inset(11.0);
    let at = square.left_bottom() + xy(s * SQUARE.x, -v * SQUARE.y);
    mark(p, xy(at.x.clamp(inside.left, inside.right), at.y.clamp(inside.top, inside.bottom)), MARK, m.made);

    let ppp = p.gui.pixels_per_point();
    let seam = |i: u8| if i % 6 == 0 { strip.left + f32::from(i / 6) * STRIP.x } else { ((strip.left + f32::from(i) / 6.0 * STRIP.x) * ppp).round() / ppp };
    for i in 0..6 {
        let [from, to] = [i, i + 1].map(|i| color_of([f32::from(i) / 6.0, 1.0, 1.0]));
        let part = Rect { left: seam(i), right: seam(i + 1), ..strip };
        p.paint(Shape::Gradient { rect: part, rounding: ends(round, i == 0, i == 5), colors: [from, to, from, to] });
    }
    let x = (strip.left + h * STRIP.x).clamp(strip.left + 6.0, strip.right - 6.0);
    mark(p, xy(x, strip.middle().y), MARK_ON_STRIP, full);

    if let Some((at, line)) = compared {
        let middle = p.gui.pixel_center(at.middle().x) - 0.5 / ppp;
        p.paint(Shape::rect_filled(Rect { right: middle, ..at }, ends(round, true, false), m.before));
        p.paint(Shape::rect_filled(Rect { left: middle, ..at }, ends(round, false, true), m.made));
        p.paint(Shape::rect_stroke(at, Corners::all(round), line));
    }
}

/// Rounded only at the left, the right or both.
fn ends(r: f32, left: bool, right: bool) -> Corners {
    let (left, right) = (if left { r } else { 0.0 }, if right { r } else { 0.0 });
    Corners { left_top: left, left_bottom: left, right_top: right, right_bottom: right }
}

/// A white ring that is seen on any colour.
fn mark(p: &mut Part, middle: Xy, half: Xy, fill: Color) {
    let (all, r) = (Rect::centred(middle, half * 2.0), half.x.min(half.y));
    p.paint(Shape::rect_stroke(all, Corners::all(r), Stroke::new(1.0, Color::black(150))));
    p.paint(filled(all.inset(2.0), Corners::all(r - 2.0), fill, Stroke::new(2.0, Color::WHITE)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_survive_the_way_there_and_back() {
        for i in (0..1_u32 << 24).step_by(7) {
            let [_, r, g, b] = i.to_be_bytes();
            for c in [Color::rgb(r, g, b), Color::rgb(b, g, r)] {
                assert_eq!(color_of(hsv_of(c)), c);
            }
        }
        let hues = [(0.0, [255, 0, 0]), (1.0 / 6.0, [255, 255, 0]), (0.5, [0, 255, 255])];
        for (h, [r, g, b]) in hues {
            assert_eq!(color_of([h, 1.0, 1.0]), Color::rgb(r, g, b));
        }
    }
}
