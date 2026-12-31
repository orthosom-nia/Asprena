//! Which part of a surface has to be drawn again: what differs from the last frame.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::color::Color;
use crate::draw::{Clipped, DrawList, Glyph, Corners, Shape, Stroke};
use crate::geom::{Xy, Rect};
use crate::hash::{Map, Quick};
use crate::region::Region;
use crate::pixels::PixelRect;

/// What one surface showed in its last frame.
#[derive(Debug, Default)]
pub struct Damage {
    /// Most shapes stay as they are, and to see that is quicker than to sum each up.
    shown: Vec<Clipped>,
    surface: Option<Surface>,
}

/// What all pixels depend on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    /// In pixels.
    pub size: (u32, u32),
    pub pixels_per_point: f32,
    pub clear: Color,
    /// Of the glyph pictures (`Text::generation`).
    pub generation: u64,
}

impl Surface {
    /// None: nothing of it shows.
    fn see(&self, c: &Clipped) -> Option<Seen> {
        let ppp = self.pixels_per_point;
        let area = PixelRect::around(c.bounds(1.0 / ppp.max(0.01)), ppp, self.size);
        (!area.is_empty()).then(|| Seen { look: look(c), area })
    }
}

/// A short summary of a shape.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    look: u64,
    area: PixelRect,
}

/// The two look the same. Floats compare by bits, as in the `look` hash
/// the middle of the list is judged by: -0.0 and 0.0 are different (a
/// needless redraw at worst) and a NaN shape equals itself (it draws
/// nothing either way), where PartialEq would say the opposite of both.
fn same(a: &Clipped, b: &Clipped) -> bool {
    fn bits(v: f32) -> u32 {
        v.to_bits()
    }
    fn xy(p: Xy) -> (u32, u32) {
        (bits(p.x), bits(p.y))
    }
    fn rect(r: Rect) -> ((u32, u32), (u32, u32)) {
        (xy(r.left_top()), xy(r.right_bottom()))
    }
    fn corners(c: Corners) -> [u32; 4] {
        [c.left_top, c.right_top, c.left_bottom, c.right_bottom].map(bits)
    }
    fn stroke(s: Stroke) -> (u32, Color) {
        (bits(s.width), s.color)
    }
    rect(a.clip) == rect(b.clip)
        && match (&a.shape, &b.shape) {
            (
                Shape::Rect { rect: r, rounding, fill, stroke: st, blur },
                Shape::Rect { rect: r2, rounding: rounding2, fill: fill2, stroke: st2, blur: blur2 },
            ) => rect(*r) == rect(*r2) && corners(*rounding) == corners(*rounding2) && fill == fill2 && stroke(*st) == stroke(*st2) && bits(*blur) == bits(*blur2),
            (
                Shape::Image { rect: r, rounding, image, uv, tint },
                Shape::Image { rect: r2, rounding: rounding2, image: image2, uv: uv2, tint: tint2 },
            ) => rect(*r) == rect(*r2) && corners(*rounding) == corners(*rounding2) && image == image2 && rect(*uv) == rect(*uv2) && tint == tint2,
            (
                Shape::Circle { center, radius, fill, stroke: st },
                Shape::Circle { center: c2, radius: r2, fill: fill2, stroke: st2 },
            ) => xy(*center) == xy(*c2) && bits(*radius) == bits(*r2) && fill == fill2 && stroke(*st) == stroke(*st2),
            (
                Shape::Path { points, closed, fill, stroke: st },
                Shape::Path { points: points2, closed: closed2, fill: fill2, stroke: st2 },
            ) => {
                points.len() == points2.len()
                    && points.iter().zip(points2.iter()).all(|(p, q)| xy(*p) == xy(*q))
                    && closed == closed2
                    && fill == fill2
                    && stroke(*st) == stroke(*st2)
            }
            (
                Shape::Gradient { rect: r, rounding, colors },
                Shape::Gradient { rect: r2, rounding: rounding2, colors: colors2 },
            ) => rect(*r) == rect(*r2) && corners(*rounding) == corners(*rounding2) && colors == colors2,
            (Shape::Text { pos, run, color }, Shape::Text { pos: p, run: r, color: c }) => {
                xy(*pos) == xy(*p) && color == c && (Arc::ptr_eq(run, r) || run.look == r.look)
            }
            _ => false,
        }
}

impl Damage {
    /// The area in which `list` looks different from the list of the last call; empty when
    /// nothing does. A picture must get a new id when its pixels change.
    pub fn update(&mut self, mut surface: Surface, list: &DrawList) -> Region {
        // A negative or non-finite scale would make every area wrong and
        // then compare equal to itself next frame, hiding real changes.
        surface.pixels_per_point = crate::gui::sane_ppp(surface.pixels_per_point);
        let known = self.surface.replace(surface) == Some(surface);
        let (before, now) = (&self.shown[..], &list.items[..]);
        let start = before.iter().zip(now).take_while(|(a, b)| same(a, b)).count();
        let (before, now) = (&before[start..], &now[start..]);
        let end = before.iter().rev().zip(now.iter().rev()).take_while(|(a, b)| same(a, b)).count();
        let (before, now) = (&before[..before.len() - end], &now[..now.len() - end]);
        let region = if known {
            let [before, now] = [before, now].map(|items| items.iter().filter_map(|c| surface.see(c)).collect::<Vec<_>>());
            difference(&before, &now)
        } else {
            Region::whole(surface.size)
        };
        let changed = start..start + before.len();
        self.shown.splice(changed, now.iter().cloned());
        region
    }

    /// The next frame is drawn as a whole. For when the last one did not get drawn.
    pub fn forget(&mut self) {
        self.surface = None;
    }

    /// Drops the remembered shapes and their buffer. The next frame is drawn as a whole.
    pub fn clear(&mut self) {
        self.shown.clear();
        self.shown.shrink_to_fit();
        self.surface = None;
    }
}

/// Around everything that is not in both, in the same order. What is in both looks the same
/// outside of that area.
fn difference(before: &[Seen], now: &[Seen]) -> Region {
    let around = |seen: &mut dyn Iterator<Item = &Seen>| {
        let mut r = Region::EMPTY;
        seen.for_each(|s| r.add(s.area));
        r
    };
    if before.is_empty() || now.is_empty() {
        return around(&mut before.iter().chain(now));
    }
    // Pairs of equal shapes: the first with the first, the second with the second …
    let mut places: Map<u64, Vec<usize>> = Map::default();
    for (i, s) in before.iter().enumerate().rev() {
        places.entry(s.look).or_default().push(i);
    }
    let pairs: Vec<(usize, usize)> = now.iter().enumerate().filter_map(|(i, s)| Some((places.get_mut(&s.look)?.pop()?, i))).collect();
    let (mut kept_before, mut kept_now) = (vec![false; before.len()], vec![false; now.len()]);
    for i in longest_rising(&pairs) {
        kept_before[pairs[i].0] = true;
        kept_now[pairs[i].1] = true;
    }
    let gone = before.iter().zip(&kept_before);
    let new = now.iter().zip(&kept_now);
    around(&mut gone.chain(new).filter(|(_, kept)| !**kept).map(|(s, _)| s))
}

/// Indices of the longest part (with gaps) of `pairs` whose first numbers rise.
fn longest_rising(pairs: &[(usize, usize)]) -> Vec<usize> {
    // `ends[n]`: the pair with the lowest first number that ends such a part of n + 1 pairs.
    let mut ends: Vec<usize> = Vec::new();
    let mut previous = vec![None; pairs.len()];
    for (i, p) in pairs.iter().enumerate() {
        let n = ends.partition_point(|e| pairs[*e].0 < p.0);
        previous[i] = n.checked_sub(1).map(|n| ends[n]);
        if n == ends.len() {
            ends.push(i);
        } else {
            ends[n] = i;
        }
    }
    std::iter::successors(ends.last().copied(), |i| previous[*i]).collect()
}

/// The same for glyphs (`GlyphRun::look`).
pub(crate) fn look_of(glyphs: &[Glyph]) -> u64 {
    let h = &mut Quick::default();
    for g in glyphs {
        rect(h, g.rect);
        g.uv.hash(h);
    }
    h.finish()
}

/// Two shapes with the same number look the same.
fn look(c: &Clipped) -> u64 {
    let h = &mut Quick::default();
    rect(h, c.clip);
    std::mem::discriminant(&c.shape).hash(h);
    match &c.shape {
        Shape::Rect { rect: r, rounding: round, fill, stroke: s, blur } => {
            rect(h, *r);
            rounding(h, *round);
            fill.0.hash(h);
            stroke(h, *s);
            number(h, *blur);
        }
        Shape::Image { rect: r, rounding: round, image, uv, tint } => {
            rect(h, *r);
            rounding(h, *round);
            image.hash(h);
            rect(h, *uv);
            tint.0.hash(h);
        }
        Shape::Circle { center, radius, fill, stroke: s } => {
            point(h, *center);
            number(h, *radius);
            fill.0.hash(h);
            stroke(h, *s);
        }
        Shape::Path { points, closed, fill, stroke: s } => {
            points.len().hash(h);
            points.iter().for_each(|p| point(h, *p));
            closed.hash(h);
            fill.0.hash(h);
            stroke(h, *s);
        }
        Shape::Gradient { rect: r, rounding: round, colors } => {
            rect(h, *r);
            rounding(h, *round);
            colors.iter().for_each(|c| c.0.hash(h));
        }
        Shape::Text { pos, run, color } => {
            point(h, *pos);
            color.0.hash(h);
            run.look.hash(h);
        }
    }
    h.finish()
}

fn number(h: &mut Quick, v: f32) {
    h.write_u32(v.to_bits());
}
fn point(h: &mut Quick, p: Xy) {
    number(h, p.x);
    number(h, p.y);
}
fn rect(h: &mut Quick, r: Rect) {
    point(h, r.left_top());
    point(h, r.right_bottom());
}
fn rounding(h: &mut Quick, r: Corners) {
    [r.left_top, r.right_top, r.left_bottom, r.right_bottom].into_iter().for_each(|v| number(h, v));
}
fn stroke(h: &mut Quick, s: Stroke) {
    number(h, s.width);
    s.color.0.hash(h);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::xy;

    const SURFACE: Surface = Surface { size: (200, 100), pixels_per_point: 1.0, clear: Color::TRANSPARENT, generation: 0 };

    fn square(x: f32, y: f32) -> Shape {
        Shape::rect_filled(Rect::new(xy(x, y), xy(10.0, 10.0)), Corners::SQUARE, Color::WHITE)
    }

    fn list(shapes: &[Shape]) -> DrawList {
        let mut l = DrawList::default();
        l.extend(Rect::ALL, shapes.iter().cloned());
        l
    }

    /// With the soft edge around it.
    fn around(x: i32, y: i32) -> PixelRect {
        PixelRect { left: x - 1, top: y - 1, right: x + 11, bottom: y + 11 }
    }

    #[test]
    fn only_what_changed_counts() {
        let mut d = Damage::default();
        let row: Vec<Shape> = (0..5).map(|i| square(20.0 + 30.0 * i as f32, 20.0)).collect();
        assert_eq!(d.update(SURFACE, &list(&row)), Region::whole(SURFACE.size), "the first frame");
        assert!(d.update(SURFACE, &list(&row)).is_empty(), "nothing changed");

        let mut less = row.clone();
        less.remove(2);
        assert_eq!(d.update(SURFACE, &list(&less)), around(80, 20).into(), "one went away");
        assert_eq!(d.update(SURFACE, &list(&row)), around(80, 20).into(), "and came back");

        let mut moved = row.clone();
        moved[1] = square(50.0, 60.0);
        assert_eq!(d.update(SURFACE, &list(&moved)), around(50, 20).union(around(50, 60)).into(), "where it was and is");
        // Outside of the surface nobody sees it.
        moved.push(square(500.0, 0.0));
        assert!(d.update(SURFACE, &list(&moved)).is_empty());
    }

    #[test]
    fn minus_zero_and_nan_compare_by_bits() {
        let mut d = Damage::default();
        let at = |x: f32| list(&[square(x, 20.0)]);
        d.update(SURFACE, &at(0.0));
        assert!(!d.update(SURFACE, &at(-0.0)).is_empty(), "-0 is a change (redrawn, harmlessly)");
        assert!(d.update(SURFACE, &at(-0.0)).is_empty());
        let nan = list(&[square(f32::NAN, 20.0)]);
        d.update(SURFACE, &nan);
        assert!(d.update(SURFACE, &nan).is_empty(), "a NaN shape equals itself");
        // A negative scale is sanitised, not remembered as-is.
        let bad = Surface { pixels_per_point: -2.0, ..SURFACE };
        d.update(bad, &at(20.0));
        assert!(d.update(bad, &at(20.0)).is_empty());
        assert!(!d.update(bad, &at(50.0)).is_empty(), "changes still show");
    }

    #[test]
    fn the_order_counts() {
        let mut d = Damage::default();
        let mut row: Vec<Shape> = (0..5).map(|i| square(20.0 + 30.0 * i as f32, 20.0)).collect();
        d.update(SURFACE, &list(&row));
        // The first one is now in front of all others, which keep their order.
        row.rotate_left(1);
        assert_eq!(d.update(SURFACE, &list(&row)), around(20, 20).into());
    }

    #[test]
    fn everything_is_drawn_when_all_pixels_are_wrong() {
        let mut d = Damage::default();
        let l = list(&[square(20.0, 20.0)]);
        d.update(SURFACE, &l);
        let surfaces = [
            Surface { generation: 1, ..SURFACE },
            Surface { clear: Color::BLACK, ..SURFACE },
            Surface { pixels_per_point: 2.0, ..SURFACE },
            Surface { size: (300, 100), ..SURFACE },
        ];
        for s in surfaces {
            assert_eq!(d.update(s, &l), Region::whole(s.size));
            assert!(d.update(s, &l).is_empty());
        }
        d.forget();
        assert_eq!(d.update(surfaces[3], &l), Region::whole((300, 100)));
    }
}
