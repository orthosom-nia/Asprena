//! Rectangles of whole pixels.

use crate::geom::Rect;

/// Whole pixels; right and bottom are outside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PixelRect {
    pub const EMPTY: Self = Self { left: 0, top: 0, right: 0, bottom: 0 };

    pub fn whole(size: (u32, u32)) -> Self {
        Self { left: 0, top: 0, right: size.0 as i32, bottom: size.1 as i32 }
    }
    /// The pixels `r` touches, at most the whole surface of `size`.
    pub fn around(r: Rect, pixels_per_point: f32, size: (u32, u32)) -> Self {
        // `as` clamps infinities.
        Self {
            left: (r.left * pixels_per_point).floor().max(0.0) as i32,
            top: (r.top * pixels_per_point).floor().max(0.0) as i32,
            right: (r.right * pixels_per_point).ceil().min(size.0 as f32) as i32,
            bottom: (r.bottom * pixels_per_point).ceil().min(size.1 as f32) as i32,
        }
    }
    pub(crate) fn area(&self) -> i64 {
        i64::from((self.right - self.left).max(0)) * i64::from((self.bottom - self.top).max(0))
    }
    pub fn is_empty(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }
    /// The smallest rectangle around both.
    pub fn union(&self, o: Self) -> Self {
        if self.is_empty() {
            return o;
        }
        if o.is_empty() {
            return *self;
        }
        Self {
            left: self.left.min(o.left),
            top: self.top.min(o.top),
            right: self.right.max(o.right),
            bottom: self.bottom.max(o.bottom),
        }
    }
    pub fn intersect(&self, o: Self) -> Self {
        Self {
            left: self.left.max(o.left),
            top: self.top.max(o.top),
            right: self.right.min(o.right),
            bottom: self.bottom.min(o.bottom),
        }
    }
}
