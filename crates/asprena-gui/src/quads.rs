//! Shapes to quads.
//!
//! Every shape, however round, is one [`Quad`]: a rectangle of pixels and the numbers that
//! say what is in it. How much of each pixel the shape covers is worked out where the pixel
//! is drawn, by the shader (quad.hlsl) or by [`Shader`], which does the same sums.
//!
//! An edge covers a pixel as far as the pixel, a square, lies behind it. So edges on whole
//! pixels are sharp, others are soft over one pixel, and lines thinner than a pixel get
//! fainter. A fill and its outline share one sum and leave no seam between them.

use std::ops::Range;

use crate::color::Color;
use crate::draw::{DrawList, Corners, Shape, Stroke};
use crate::geom::Rect;
use crate::pixels::PixelRect;

/// What a quad shows, and what its numbers mean.
pub mod kind {
    /// `body`: left top on the surface, left top in the atlas.
    pub const GLYPH: u32 = 0;
    /// `body`: the rectangle; `more`: corner radii (left top, right top, left bottom, right
    /// bottom); `line` lies outside it, `width` wide; `soft`: how wide the edges fade.
    pub const BOX: u32 = 1;
    /// `body`: the rectangle; `more`: the part of the picture; `line`: corner radii in half
    /// pixels.
    pub const IMAGE: u32 = 2;
    /// `body`: the first point and how many; `line`, `width` wide, runs through them.
    pub const LINE: u32 = 3;
    /// The same, from the last point back to the first, and filled.
    pub const LOOP: u32 = 4;
    /// `body`: the rectangle; `fill`, `line` and the two halves of `more`: the colours of its
    /// corners; `width` and `soft`: corner radii in half pixels. All but the first two are
    /// bytes, two to a number (see `pair`).
    pub const GRADIENT: u32 = 5;
}

/// One thing to draw, in pixels of the surface. The GPU gets it as it is.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Quad {
    /// The only pixels it may colour: left, top, right, bottom (outside).
    pub cover: [u16; 4],
    pub body: [f32; 4],
    pub more: [f32; 4],
    pub fill: Color,
    pub line: Color,
    pub width: f32,
    pub soft: f32,
    pub kind: u32,
}

/// Quads that need the same picture; without one, any will do.
#[derive(Clone, Debug, PartialEq)]
pub struct Batch {
    pub image: Option<u64>,
    pub quads: Range<u32>,
}

/// Everything to draw: a draw call per batch.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Quads {
    pub quads: Vec<Quad>,
    /// Of lines and loops, in pixels.
    pub points: Vec<[f32; 2]>,
    pub batches: Vec<Batch>,
}

impl Quads {
    /// Replaces the contents with what `list` shows in `region` (of a surface of `size`).
    pub fn fill(&mut self, list: &DrawList, ppp: f32, size: (u32, u32), region: PixelRect) {
        self.quads.clear();
        self.points.clear();
        self.batches.clear();
        let ppp = ppp.max(0.01);
        let region = region.intersect(PixelRect::whole(size));
        for item in &list.items {
            let clip = PixelRect::around(item.clip, ppp, size).intersect(region);
            let cover = PixelRect::around(item.shape.bounds(1.0 / ppp), ppp, size).intersect(clip);
            if cover.is_empty() {
                continue;
            }
            let first = self.quads.len() as u32;
            self.shape(&item.shape, ppp, clip, cover);
            let last = self.quads.len() as u32;
            if first == last {
                continue;
            }
            let image = match item.shape {
                Shape::Image { image, .. } => Some(image),
                _ => None,
            };
            match self.batches.last_mut() {
                Some(b) if image.is_none() || b.image.is_none() || b.image == image => {
                    b.quads.end = last;
                    b.image = b.image.or(image);
                }
                _ => self.batches.push(Batch { image, quads: first..last }),
            }
        }
    }

    fn shape(&mut self, shape: &Shape, ppp: f32, clip: PixelRect, cover: PixelRect) {
        let quad = |kind, cover: PixelRect| Quad {
            cover: corners(cover),
            body: [0.0; 4],
            more: [0.0; 4],
            fill: Color::TRANSPARENT,
            line: Color::TRANSPARENT,
            width: 0.0,
            soft: 1.0,
            kind,
        };
        match shape {
            Shape::Text { pos, run, color } => {
                if *color == Color::TRANSPARENT {
                    return;
                }
                // Glyphs are pictures of whole pixels: start on one.
                let (x, y) = ((pos.x * ppp).round(), (pos.y * ppp).round());
                for g in &run.glyphs {
                    let (left, top) = ((g.rect.left * ppp).round() + x, (g.rect.top * ppp).round() + y);
                    let [u, v, right, bottom] = g.uv;
                    let (w, h) = (i32::from(right - u), i32::from(bottom - v));
                    let (l, t) = (left as i32, top as i32);
                    let cover = PixelRect { left: l, top: t, right: l.saturating_add(w), bottom: t.saturating_add(h) }.intersect(clip);
                    if !cover.is_empty() {
                        self.quads.push(Quad { body: [left, top, f32::from(u), f32::from(v)], fill: *color, ..quad(kind::GLYPH, cover) });
                    }
                }
            }
            Shape::Rect { rect, rounding, fill, stroke, blur } => {
                self.rect(*rect, *rounding, *fill, *stroke, *blur, ppp, quad(kind::BOX, cover));
            }
            Shape::Circle { center, radius, fill, stroke } => {
                let r = Rect::centred(*center, crate::geom::Xy::both(2.0 * radius));
                self.rect(r, Corners::all(*radius), *fill, *stroke, 0.0, ppp, quad(kind::BOX, cover));
            }
            Shape::Image { rect, rounding, uv, tint, .. } => {
                if rect.is_empty() || *tint == Color::TRANSPARENT {
                    return;
                }
                let radii = radii(*rect, *rounding, ppp).map(|r| (r * 2.0).round() as u8);
                self.quads.push(Quad {
                    body: scaled(*rect, ppp),
                    more: [uv.left, uv.top, uv.right, uv.bottom],
                    fill: *tint,
                    line: Color(radii),
                    ..quad(kind::IMAGE, cover)
                });
            }
            Shape::Path { points, closed, fill, stroke } => {
                let fill = if *closed { *fill } else { Color::TRANSPARENT };
                if fill == Color::TRANSPARENT && stroke.is_empty() {
                    return;
                }
                let first = self.points.len();
                for p in points.iter() {
                    let p = [p.x * ppp, p.y * ppp];
                    // A doubled point has no direction.
                    if self.points[first..].last() != Some(&p) {
                        self.points.push(p);
                    }
                }
                if *closed && self.points.len() > first + 1 && self.points.last() == self.points.get(first) {
                    self.points.pop();
                }
                let n = self.points.len() - first;
                if n < 2 {
                    self.points.truncate(first);
                    return;
                }
                let kind = if *closed { kind::LOOP } else { kind::LINE };
                let (line, width) = if stroke.is_empty() { (Color::TRANSPARENT, 0.0) } else { (stroke.color, stroke.width * ppp) };
                self.quads.push(Quad { body: [first as f32, n as f32, 0.0, 0.0], fill, line, width, ..quad(kind, cover) });
            }
            Shape::Gradient { rect, rounding, colors } => {
                if rect.is_empty() {
                    return;
                }
                let [left_top, right_top, left_bottom, right_bottom] = radii(*rect, *rounding, ppp).map(|r| (r * 2.0).round() as u8);
                let [a, b, Color([r, g, bl, al]), Color([r2, g2, b2, a2])] = *colors;
                self.quads.push(Quad {
                    body: scaled(*rect, ppp),
                    more: [pair(r, g), pair(bl, al), pair(r2, g2), pair(b2, a2)],
                    fill: a,
                    line: b,
                    width: pair(left_top, right_top),
                    soft: pair(left_bottom, right_bottom),
                    ..quad(kind::GRADIENT, cover)
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rect(&mut self, rect: Rect, rounding: Corners, fill: Color, stroke: Stroke, blur: f32, ppp: f32, quad: Quad) {
        if rect.is_empty() || (fill == Color::TRANSPARENT && stroke.is_empty()) {
            return;
        }
        let mut body = scaled(rect, ppp);
        let mut more = radii(rect, rounding, ppp);
        let (line, width) = if stroke.is_empty() { (Color::TRANSPARENT, 0.0) } else { (stroke.color, stroke.width * ppp) };
        if width > 0.0 && width < 2.0 {
            // On whole pixels, so a thin outline is equally sharp all around.
            body = body.map(f32::round);
        }
        let mut soft = 1.0;
        if blur * ppp > 1.0 {
            // A wide soft edge, on corners rounder by half of it.
            let short = (body[2] - body[0]).min(body[3] - body[1]);
            soft = (blur * ppp).min(short).max(1.0);
            more = more.map(|r| (r + 0.5 * soft).min(0.5 * short));
        }
        self.quads.push(Quad { body, more, fill, line, width, soft, ..quad });
    }
}

/// Two bytes as a number that a float holds exactly.
fn pair(a: u8, b: u8) -> f32 {
    f32::from(a) * 256.0 + f32::from(b)
}
fn unpair(v: f32) -> [f32; 2] {
    let a = (v / 256.0).floor();
    [a, v - 256.0 * a]
}

fn corners(r: PixelRect) -> [u16; 4] {
    [r.left, r.top, r.right, r.bottom].map(|v| v.clamp(0, i32::from(u16::MAX)) as u16)
}

fn scaled(r: Rect, ppp: f32) -> [f32; 4] {
    [r.left * ppp, r.top * ppp, r.right * ppp, r.bottom * ppp]
}

/// Left top, right top, left bottom, right bottom, in pixels.
fn radii(rect: Rect, r: Corners, ppp: f32) -> [f32; 4] {
    let most = 0.5 * rect.width().min(rect.height());
    [r.left_top, r.right_top, r.left_bottom, r.right_bottom].map(|r| r.min(most).max(0.0) * ppp)
}

/// The shader's sums, for drawing without a GPU. Colours are premultiplied, from 0 to 1.
pub struct Shader<'a> {
    pub points: &'a [[f32; 2]],
    pub atlas: &'a crate::Atlas,
}

type Rgba = [f32; 4];

fn rgba(c: Color) -> Rgba {
    c.0.map(|v| f32::from(v) / 255.0)
}

fn over(front: Rgba, back: Rgba) -> Rgba {
    std::array::from_fn(|i| front[i] + back[i] * (1.0 - front[3]))
}

impl Shader<'_> {
    /// What `q` adds to the pixel, which lies in its cover. `image`: its picture's texel at
    /// 0..=1.
    pub fn pixel(&self, q: &Quad, x: i32, y: i32, image: &dyn Fn(f32, f32) -> Rgba) -> Rgba {
        let p = [x as f32 + 0.5, y as f32 + 0.5];
        let (fill, line) = (rgba(q.fill), rgba(q.line));
        match q.kind {
            kind::GLYPH => {
                let [u, v] = [q.body[2] + p[0] - q.body[0], q.body[3] + p[1] - q.body[1]];
                let at = v as usize * self.atlas.size().0 as usize + u as usize;
                let c = thicken(f32::from(self.atlas.pixels()[at]) / 255.0, fill);
                fill.map(|v| v * c)
            }
            kind::BOX => {
                let inner = box_cover(p, q.body, q.more, q.soft);
                if q.width <= 0.0 {
                    return fill.map(|v| v * inner);
                }
                let w = q.width;
                let body = [q.body[0] - w, q.body[1] - w, q.body[2] + w, q.body[3] + w];
                let outer = box_cover(p, body, q.more.map(|r| if r > 0.0 { r + w } else { 0.0 }), q.soft);
                std::array::from_fn(|i| fill[i] * inner + line[i] * (outer - inner).max(0.0))
            }
            kind::IMAGE => {
                let radii = q.line.0.map(|r| f32::from(r) * 0.5);
                let c = box_cover(p, q.body, radii, 1.0);
                let part = |i: usize| q.more[i] + (q.more[i + 2] - q.more[i]) * ((p[i] - q.body[i]) / (q.body[i + 2] - q.body[i])).clamp(0.0, 1.0);
                let texel = image(part(0), part(1));
                std::array::from_fn(|i| texel[i] * fill[i] * c)
            }
            kind::LINE | kind::LOOP => {
                let first = q.body[0] as usize;
                let points = &self.points[first..first + q.body[1] as usize];
                let (inside, along) = path_cover(p, points, q.kind == kind::LOOP, q.width * 0.5);
                over(line.map(|v| v * along), fill.map(|v| v * inside))
            }
            _ => {
                let ([left_top, right_top], [left_bottom, right_bottom]) = (unpair(q.width), unpair(q.soft));
                let c = box_cover(p, q.body, [left_top, right_top, left_bottom, right_bottom].map(|r| r * 0.5), 1.0);
                let [x, y] = [0, 1].map(|i| ((p[i] - q.body[i]) / (q.body[i + 2] - q.body[i])).clamp(0.0, 1.0));
                let [rg, ba, rg2, ba2] = q.more.map(unpair);
                let below = [[rg[0], rg[1], ba[0], ba[1]], [rg2[0], rg2[1], ba2[0], ba2[1]]].map(|c| c.map(|v| v / 255.0));
                let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
                std::array::from_fn(|i| mix(mix(fill[i], line[i], x), mix(below[0][i], below[1][i], x), y) * c)
            }
        }
    }
}

/// Letters are mixed with the ground byte by byte, which leaves the edges of light letters
/// too dark: half white on black sends out only a fifth of the light. So the lighter a letter,
/// the more its half covered pixels are raised. Dark ones look right as they are.
fn thicken(a: f32, color: Rgba) -> f32 {
    let [r, g, b, alpha] = color;
    let light = (0.3 * r + 0.6 * g + 0.1 * b) / alpha.max(1.0 / 255.0);
    a + THICKEN * light * a * (1.0 - a)
}
/// Below 1, so that more of a letter in a pixel never shows less.
const THICKEN: f32 = 0.8;

/// How much of a pixel around `p` lies in the box.
fn box_cover(p: [f32; 2], b: [f32; 4], radii: [f32; 4], soft: f32) -> f32 {
    let half = [(b[2] - b[0]) * 0.5, (b[3] - b[1]) * 0.5];
    let from = [p[0] - (b[0] + b[2]) * 0.5, p[1] - (b[1] + b[3]) * 0.5];
    let r = radii[usize::from(from[0] > 0.0) + 2 * usize::from(from[1] > 0.0)];
    let q = [from[0].abs() - half[0] + r, from[1].abs() - half[1] + r];
    let out = q[0].max(0.0).hypot(q[1].max(0.0)) + q[0].max(q[1]).min(0.0) - r;
    let round = (0.5 - out / soft).clamp(0.0, 1.0);
    if soft > 1.0 {
        return round;
    }
    // Exact where it is straight, however thin it is.
    let side = |i: usize| ((p[i] + 0.5).min(b[i + 2]) - (p[i] - 0.5).max(b[i])).clamp(0.0, 1.0);
    let square = side(0) * side(1);
    if r > 0.0 {
        round.min(square)
    } else {
        square
    }
}

/// How much of a pixel around `p` lies inside the loop, and how much on its line, which is
/// two `half`s wide.
fn path_cover(p: [f32; 2], points: &[[f32; 2]], closed: bool, half: f32) -> (f32, f32) {
    let n = points.len();
    let sub = |a: [f32; 2], b: [f32; 2]| [a[0] - b[0], a[1] - b[1]];
    let dot = |a: [f32; 2], b: [f32; 2]| a[0] * b[0] + a[1] * b[1];
    // The part of a pixel at this distance from the middle of the line.
    let across = |u: f32| ((u + 0.5).min(half) - (u - 0.5).max(-half)).clamp(0.0, 1.0);
    let (mut line, mut nearest, mut inside) = (0.0_f32, f32::INFINITY, false);
    let edge = |i: usize| {
        let (a, b) = (points[i % n], points[(i + 1) % n]);
        let d = sub(b, a);
        let len = dot(d, d).sqrt();
        let d = [d[0] / len, d[1] / len];
        let v = sub(p, a);
        // How far along, how far to the side.
        (a, b, d, dot(v, d), v[0] * d[1] - v[1] * d[0], len)
    };
    let edges = if closed { n } else { n - 1 };
    for i in 0..edges {
        let (a, b, d, t, side, len) = edge(i);
        let beside = [p[0] - a[0] - d[0] * t.clamp(0.0, len), p[1] - a[1] - d[1] * t.clamp(0.0, len)];
        nearest = nearest.min(dot(beside, beside));
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
        let (starts, ends) = (!closed && i == 0, !closed && i + 1 == edges);
        // Cut square at the two ends of a line.
        let from = if starts { (t + 0.5).clamp(0.0, 1.0) } else { f32::from(t >= 0.0) };
        let to = if ends { (len - t + 0.5).clamp(0.0, 1.0) } else { f32::from(t <= len) };
        line = line.max(across(side.abs()) * from.min(to));
        if !ends && t > len {
            // Outside of a corner: beyond this edge, before the next one.
            let (_, _, next, t2, side2, _) = edge(i + 1);
            if t2 < 0.0 {
                let u = if dot(d, next) >= 0.0 {
                    side.abs().max(side2.abs())
                } else {
                    // A sharp one is rounded.
                    let v = sub(p, b);
                    dot(v, v).sqrt()
                };
                line = line.max(across(u));
            }
        }
    }
    let d = nearest.sqrt();
    let inside = if closed { (0.5 + if inside { d } else { -d }).clamp(0.0, 1.0) } else { 0.0 };
    (inside, line)
}

/// How far, at most, a line reaches to the side of its points, for each unit of half width:
/// a corner up to a right angle is pointed, a sharper one is round.
pub(crate) const REACH: f32 = std::f32::consts::SQRT_2;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::draw::{Glyph, GlyphRun};
    use crate::geom::{xy, Xy};
    use crate::Atlas;

    const RED: Color = Color::rgb(255, 0, 0);
    const BLUE: Color = Color::rgb(0, 0, 255);
    const SIZE: (u32, u32) = (200, 100);

    fn quads(shapes: &[Shape], ppp: f32, region: Option<PixelRect>) -> Quads {
        let mut l = DrawList::default();
        l.extend(Rect::ALL, shapes.iter().cloned());
        let mut q = Quads::default();
        q.fill(&l, ppp, SIZE, region.unwrap_or(PixelRect::whole(SIZE)));
        q
    }

    /// Of the first quad, also outside of its cover.
    fn at(shape: &Shape, x: i32, y: i32) -> Rgba {
        let q = quads(std::slice::from_ref(shape), 1.0, None);
        let atlas = Atlas::new(64, 64, 64);
        Shader { points: &q.points, atlas: &atlas }.pixel(&q.quads[0], x, y, &|_, _| [1.0; 4])
    }

    fn total(shape: &Shape) -> f32 {
        (0..100).flat_map(|y| (0..200).map(move |x| (x, y))).map(|(x, y)| at(shape, x, y)[3]).sum()
    }

    fn square(x: f32) -> Shape {
        Shape::rect_filled(Rect::new(xy(x, 10.0), xy(20.0, 20.0)), Corners::all(4.0), RED)
    }

    #[test]
    fn a_quad_is_small_and_one_is_enough() {
        assert_eq!(std::mem::size_of::<Quad>(), 60);
        let r = Rect::new(xy(10.0, 10.0), xy(80.0, 40.0));
        let card = Shape::Rect { rect: r, rounding: Corners::all(12.0), fill: RED, stroke: Stroke::new(1.0, BLUE), blur: 0.0 };
        assert_eq!(quads(&[card, Shape::circle_filled(r.middle(), 9.0, BLUE)], 1.0, None).quads.len(), 2);
    }

    #[test]
    fn a_new_batch_only_for_another_picture() {
        let uv = Rect::new(Xy::ZERO, xy(1.0, 1.0));
        let image = |n| Shape::Image { rect: uv.grow(20.0), rounding: Corners::SQUARE, image: n, uv, tint: Color::WHITE };
        let mut l = DrawList::default();
        l.push(Rect::ALL, square(10.0));
        l.push(Rect::new(Xy::ZERO, xy(100.0, 100.0)), square(40.0));
        l.extend(Rect::ALL, [image(1), square(70.0), image(1), image(2), square(10.0)]);
        let mut q = Quads::default();
        q.fill(&l, 1.0, SIZE, PixelRect::whole(SIZE));
        assert_eq!(q.batches, [Batch { image: Some(1), quads: 0..5 }, Batch { image: Some(2), quads: 5..7 }]);
    }

    #[test]
    fn only_what_is_in_the_region_is_drawn_and_cut_to_it() {
        let region = PixelRect { left: 95, top: 0, right: 400, bottom: 15 };
        let q = quads(&[square(10.0), square(100.0), square(500.0)], 1.0, Some(region));
        assert_eq!(q.quads.len(), 1);
        let [left, top, right, bottom] = q.quads[0].cover;
        assert!(left >= 95 && top <= 10 && right <= 125 && bottom == 15);
        assert!(quads(&[square(10.0)], 1.0, Some(PixelRect { left: 50, top: 0, right: 60, bottom: 100 })).quads.is_empty());
    }

    #[test]
    fn edges_on_whole_pixels_are_sharp_and_others_cover_what_they_cover() {
        let r = |x: f32, w: f32| Shape::rect_filled(Rect::new(xy(x, 10.0), xy(w, 20.0)), Corners::SQUARE, RED);
        assert_eq!([9, 10, 29, 30].map(|x| at(&r(10.0, 20.0), x, 15)[3]), [0.0, 1.0, 1.0, 0.0]);
        assert!((at(&r(10.25, 20.0), 10, 15)[3] - 0.75).abs() < 1e-4);
        assert!((at(&r(10.3, 0.4), 10, 15)[3] - 0.4).abs() < 1e-4, "thinner than a pixel");
        for (shape, area) in [
            (r(10.3, 0.4), 8.0),
            (Shape::circle_filled(xy(50.3, 40.6), 15.0, RED), 15.0 * 15.0 * std::f32::consts::PI),
            (Shape::circle_stroke(xy(50.3, 40.6), 14.0, Stroke::new(2.0, RED)), (16.0 * 16.0 - 14.0 * 14.0) * std::f32::consts::PI),
            (Shape::segment(xy(20.0, 20.0), xy(60.0, 50.0), Stroke::new(3.0, RED)), 150.0),
            (Shape::segment(xy(20.0, 20.0), xy(60.0, 50.0), Stroke::new(0.5, RED)), 25.0),
            // A right angle, pointed: half the width more on one side, as much less on the other.
            (Shape::line(vec![xy(20.0, 60.0), xy(20.0, 20.0), xy(60.0, 20.0)], Stroke::new(4.0, RED)), 320.0),
            (Shape::convex_polygon(vec![xy(20.0, 20.0), xy(60.0, 20.0), xy(20.0, 60.0)], RED, Stroke::NONE), 800.0),
        ] {
            let got = total(&shape);
            assert!((got - area).abs() < 0.02 * area, "{shape:?}: {got}, not {area}");
        }
    }

    #[test]
    fn a_fill_and_its_outline_have_no_seam() {
        for radius in [0.0, 6.0] {
            for x in [10.0, 10.4] {
                let r = Rect::new(xy(x, 10.3), xy(30.0, 20.0));
                let s = Shape::Rect { rect: r, rounding: Corners::all(radius), fill: RED, stroke: Stroke::new(2.5, BLUE), blur: 0.0 };
                let whole = Shape::rect_filled(r.grow(2.5), Corners::all(if radius > 0.0 { radius + 2.5 } else { 0.0 }), RED);
                for (x, y) in (0..40).flat_map(|y| (0..60).map(move |x| (x, y))) {
                    let (a, b) = (at(&s, x, y), at(&whole, x, y));
                    assert!((a[3] - b[3]).abs() < 1e-4 && (a[0] + a[2] - a[3]).abs() < 1e-4, "{x} {y}: {a:?}, {b:?}");
                }
            }
        }
    }

    /// A partial redraw relies on this: the bounds hold all a shape colours.
    #[test]
    fn nothing_is_cut_off_by_the_bounds() {
        let r = Rect::new(xy(60.0, 40.0), xy(40.0, 20.0));
        let zigzag = vec![xy(60.0, 40.0), xy(90.0, 42.0), xy(62.0, 45.0), xy(62.0, 45.0), xy(80.0, 60.0)];
        let mut shapes = vec![
            Shape::shadow(r, Corners::all(12.0), xy(0.0, 6.0), 24.0, RED),
            Shape::rect_filled(Rect::new(r.left_top(), xy(0.4, 20.0)), Corners::SQUARE, RED),
        ];
        for s in [Stroke::new(0.5, RED), Stroke::new(3.0, RED), Stroke::new(9.0, RED)] {
            shapes.extend([
                Shape::rect_stroke(r.shifted(xy(0.45, 0.55)), Corners::SQUARE, s),
                Shape::rect_stroke(r, Corners::all(30.0), s),
                Shape::circle_stroke(r.middle(), 12.0, s),
                Shape::line(zigzag.clone(), s),
                Shape::closed_line(zigzag.clone(), s),
                Shape::convex_polygon(vec![xy(60.0, 40.0), xy(120.0, 43.0), xy(60.0, 46.0)], RED, s),
            ]);
            shapes.extend(Shape::arrow(r.left_top(), xy(30.0, 10.0), s));
        }
        for shape in &shapes {
            let q = quads(std::slice::from_ref(shape), 1.0, None);
            let [l, t, right, b] = q.quads[0].cover.map(i32::from);
            for (x, y) in (0..100).flat_map(|y| (0..200).map(move |x| (x, y))) {
                let c = at(shape, x, y);
                assert!(c.iter().all(|v| v.is_finite()));
                assert!((l..right).contains(&x) && (t..b).contains(&y) || c[3] < 1e-3, "{shape:?}: {c:?} at {x} {y}");
            }
        }
    }

    #[test]
    fn a_gradient_goes_from_corner_to_corner() {
        let green = Color::premultiplied(3, 90, 7, 128);
        let r = Rect::new(xy(10.0, 10.0), xy(101.0, 51.0));
        let s = |radius| Shape::Gradient { rect: r, rounding: Corners::all(radius), colors: [RED, BLUE, green, Color::TRANSPARENT] };
        assert_eq!(quads(&[s(0.0)], 1.0, None).quads.len(), 1);
        let near = |x, y, c: [f32; 4]| {
            let got = at(&s(0.0), x, y);
            assert!((0..4).all(|i| (got[i] - c[i]).abs() < 0.02), "{x} {y}: {got:?}, not {c:?}");
        };
        let g = rgba(green);
        near(10, 10, rgba(RED));
        near(110, 10, rgba(BLUE));
        near(10, 60, g);
        near(110, 60, [0.0; 4]);
        near(60, 10, [0.5, 0.0, 0.5, 1.0]);
        near(60, 35, std::array::from_fn(|i| 0.25 * (rgba(RED)[i] + rgba(BLUE)[i] + g[i])));
        assert_eq!([at(&s(0.0), 9, 30), at(&s(9.0), 10, 10)], [[0.0; 4]; 2], "only inside, and its corners can be round");
        assert!(at(&s(9.0), 10, 30)[3] > 0.7);
    }

    #[test]
    fn text_starts_on_a_whole_pixel_and_reads_its_texels() {
        let g = Glyph { rect: Rect::new(xy(1.0, 2.0), xy(8.0, 16.0)), uv: [16, 8, 24, 24] };
        let run = Arc::new(GlyphRun::new(vec![g], xy(10.0, 20.0)));
        let q = quads(&[Shape::Text { pos: xy(10.4, 10.6), run, color: RED }], 1.0, None);
        assert_eq!(q.quads.len(), 1);
        assert_eq!(q.quads[0].cover, [11, 13, 19, 29]);
        assert_eq!(q.quads[0].body, [11.0, 13.0, 16.0, 8.0]);
    }

    #[test]
    fn light_letters_are_thickened_and_dark_ones_are_not() {
        let (white, black) = ([1.0; 4], [0.0, 0.0, 0.0, 1.0]);
        for i in 0..=255 {
            let a = i as f32 / 255.0;
            assert_eq!(thicken(a, black), a);
            assert!((a..=1.0).contains(&thicken(a, white)), "{a}");
            assert!(i == 0 || thicken(a, white) > thicken(a - 1.0 / 255.0, white));
            // As much for a letter that is seen through.
            assert!((thicken(a, [0.4; 4]) - thicken(a, white)).abs() < 1e-6);
        }
        assert_eq!((thicken(0.0, white), thicken(1.0, white), thicken(0.5, [0.0; 4])), (0.0, 1.0, 0.5));
    }

    #[test]
    fn odd_input_draws_nothing() {
        let backwards = Rect::corners(xy(50.0, 50.0), xy(10.0, 10.0));
        let one = vec![xy(5.0, 5.0); 3];
        let q = quads(
            &[
                Shape::rect_filled(backwards, Corners::all(4.0), RED),
                Shape::circle_filled(xy(50.0, 50.0), 0.0, RED),
                Shape::line(vec![xy(1.0, 1.0)], Stroke::new(1.0, RED)),
                Shape::line(vec![], Stroke::new(1.0, RED)),
                Shape::closed_line(one, Stroke::new(1.0, RED)),
                Shape::Text { pos: Xy::ZERO, run: Arc::new(GlyphRun::new(vec![], xy(0.0, 0.0))), color: RED },
            ],
            1.0,
            None,
        );
        assert_eq!(q, Quads::default());
    }
}
