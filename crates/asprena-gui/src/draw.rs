//! What a screen draws: a list of shapes, each with the area it may cover.

use std::sync::Arc;

use crate::color::Color;
use crate::geom::{Xy, Rect};
use crate::quads::REACH;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub color: Color,
}

impl Stroke {
    pub const NONE: Self = Self { width: 0.0, color: Color::TRANSPARENT };

    pub const fn new(width: f32, color: Color) -> Self {
        Self { width, color }
    }
    pub fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.color == Color::TRANSPARENT
    }
}

/// Corner radii.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Corners {
    pub left_top: f32,
    pub right_top: f32,
    pub left_bottom: f32,
    pub right_bottom: f32,
}

impl Corners {
    pub const SQUARE: Self = Self::all(0.0);

    pub const fn all(r: f32) -> Self {
        Self { left_top: r, right_top: r, left_bottom: r, right_bottom: r }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    /// Relative to the run's position, on whole pixels.
    pub rect: Rect,
    /// Left, top, right, bottom in the atlas, in texels (they stay right when it grows).
    pub uv: [u16; 4],
}

/// Laid-out text.
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphRun {
    pub glyphs: Vec<Glyph>,
    /// The space it takes in a layout.
    pub size: Xy,
    /// Around the glyphs (they may stick out of `size`).
    pub ink: Rect,
    /// Some of the text did not fit and is left out.
    pub cut: bool,
    /// Runs with the same number have the same glyphs. Kept here, so that a text that stays
    /// is looked through once, not in every frame.
    pub(crate) look: u64,
}

impl GlyphRun {
    pub fn new(glyphs: Vec<Glyph>, size: Xy) -> Self {
        let ink = glyphs.iter().fold(Rect::NONE, |r, g| r.union(g.rect));
        let look = crate::damage::look_of(&glyphs);
        Self { glyphs, size, ink, cut: false, look }
    }
}

/// The points of a line. Few of them lie in the shape itself: most lines have two, and a
/// screen draws a hundred of them anew each time.
#[derive(Clone)]
pub enum Points {
    Few(u8, [Xy; Points::FEW]),
    Many(Box<[Xy]>),
}

impl Points {
    /// As many as fit without making a `Shape` larger.
    const FEW: usize = 4;
}

impl From<&[Xy]> for Points {
    fn from(points: &[Xy]) -> Self {
        if points.len() > Self::FEW {
            return Self::Many(points.into());
        }
        let mut few = [Xy::ZERO; Self::FEW];
        few[..points.len()].copy_from_slice(points);
        Self::Few(points.len() as u8, few)
    }
}
impl<const N: usize> From<[Xy; N]> for Points {
    fn from(points: [Xy; N]) -> Self {
        points.as_slice().into()
    }
}
impl From<Vec<Xy>> for Points {
    fn from(points: Vec<Xy>) -> Self {
        points.as_slice().into()
    }
}
impl std::ops::Deref for Points {
    type Target = [Xy];
    fn deref(&self) -> &[Xy] {
        match self {
            Self::Few(n, points) => &points[..usize::from(*n)],
            Self::Many(points) => points,
        }
    }
}
impl PartialEq for Points {
    fn eq(&self, o: &Self) -> bool {
        **self == **o
    }
}
impl std::fmt::Debug for Points {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// The stroke lies outside `rect`. `blur` softens the edges (shadows).
    Rect { rect: Rect, rounding: Corners, fill: Color, stroke: Stroke, blur: f32 },
    /// `image`: a picture registered with the renderer; `uv` (0..=1) is the part shown.
    Image { rect: Rect, rounding: Corners, image: u64, uv: Rect, tint: Color },
    /// The stroke lies outside `radius`.
    Circle { center: Xy, radius: f32, fill: Color, stroke: Stroke },
    /// Lines through `points`, the stroke centred on them. Only a closed path can
    /// be filled.
    Path { points: Points, closed: bool, fill: Color, stroke: Stroke },
    /// Colours that run into each other. Those of the corners: left top, right top, left
    /// bottom, right bottom.
    Gradient { rect: Rect, rounding: Corners, colors: [Color; 4] },
    Text { pos: Xy, run: Arc<GlyphRun>, color: Color },
}

impl Shape {
    pub fn map_colors(&mut self, f: impl Fn(Color) -> Color) {
        match self {
            Self::Rect { fill, stroke, .. } | Self::Circle { fill, stroke, .. } | Self::Path { fill, stroke, .. } => {
                *fill = f(*fill);
                stroke.color = f(stroke.color);
            }
            Self::Image { tint: color, .. } | Self::Text { color, .. } => *color = f(*color),
            Self::Gradient { colors, .. } => *colors = colors.map(f),
        }
    }

    pub fn rect_filled(rect: Rect, rounding: Corners, fill: Color) -> Self {
        Self::Rect { rect, rounding, fill, stroke: Stroke::NONE, blur: 0.0 }
    }
    pub fn rect_stroke(rect: Rect, rounding: Corners, stroke: Stroke) -> Self {
        Self::Rect { rect, rounding, fill: Color::TRANSPARENT, stroke, blur: 0.0 }
    }
    /// The shadow of `rect`.
    pub fn shadow(rect: Rect, rounding: Corners, offset: Xy, blur: f32, color: Color) -> Self {
        Self::Rect { rect: rect.shifted(offset), rounding, fill: color, stroke: Stroke::NONE, blur }
    }
    pub fn circle_filled(center: Xy, radius: f32, fill: Color) -> Self {
        Self::Circle { center, radius, fill, stroke: Stroke::NONE }
    }
    pub fn circle_stroke(center: Xy, radius: f32, stroke: Stroke) -> Self {
        Self::Circle { center, radius, fill: Color::TRANSPARENT, stroke }
    }
    pub fn segment(from: Xy, to: Xy, stroke: Stroke) -> Self {
        Self::line([from, to], stroke)
    }
    pub fn line(points: impl Into<Points>, stroke: Stroke) -> Self {
        Self::Path { points: points.into(), closed: false, fill: Color::TRANSPARENT, stroke }
    }
    pub fn closed_line(points: impl Into<Points>, stroke: Stroke) -> Self {
        Self::Path { points: points.into(), closed: true, fill: Color::TRANSPARENT, stroke }
    }
    pub fn convex_polygon(points: impl Into<Points>, fill: Color, stroke: Stroke) -> Self {
        Self::Path { points: points.into(), closed: true, fill, stroke }
    }
    /// From `origin` along `v`: the shaft, and the head as one bent line. The head fits the
    /// width of the line, not its length.
    pub fn arrow(origin: Xy, v: Xy, stroke: Stroke) -> [Self; 2] {
        let tip = origin + v;
        let back = tip - v.unit() * (3.5 * stroke.width);
        let side = (tip - back).turned_left() * 0.8;
        [Self::segment(origin, tip, stroke), Self::line([back + side, tip, back - side], stroke)]
    }

    /// The area it may colour, with edges softened over `feather` points (one pixel).
    /// Never too small: a redraw of only this area shows the whole shape.
    pub fn bounds(&self, feather: f32) -> Rect {
        match self {
            Self::Rect { rect, stroke, blur, .. } => {
                // Thin outlines also move to whole pixels (half a pixel at most).
                let r = rect.grow(stroke.width.max(0.0) + feather);
                if *blur > feather {
                    r.grow(0.5 * blur)
                } else {
                    r
                }
            }
            Self::Image { rect, .. } | Self::Gradient { rect, .. } => rect.grow(feather),
            Self::Circle { center, radius, stroke, .. } => {
                Rect::centred(*center, Xy::both(2.0 * (radius + stroke.width.max(0.0) + feather)))
            }
            Self::Path { points, stroke, .. } => Rect::around(points).grow(0.5 * REACH * stroke.width.max(0.0) + feather),
            // The position is rounded to a whole pixel.
            Self::Text { pos, run, .. } => run.ink.shifted(*pos).grow(feather),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clipped {
    pub clip: Rect,
    pub shape: Shape,
}

impl Clipped {
    /// The area it may colour.
    pub fn bounds(&self, feather: f32) -> Rect {
        self.shape.bounds(feather).intersect(self.clip)
    }
}

/// Shapes from back to front.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawList {
    pub items: Vec<Clipped>,
}

impl DrawList {
    pub fn push(&mut self, clip: Rect, shape: Shape) {
        self.items.push(Clipped { clip, shape });
    }
    pub fn extend(&mut self, clip: Rect, shapes: impl IntoIterator<Item = Shape>) {
        self.items.extend(shapes.into_iter().map(|shape| Clipped { clip, shape }));
    }
    pub fn clear(&mut self) {
        self.items.clear();
    }
}
