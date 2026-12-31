//! Places, sizes and rectangles, in UI points with y downwards.

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub};

/// Across and down: a place, a size or a way, whichever is meant.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Xy {
    pub x: f32,
    pub y: f32,
}

pub const fn xy(x: f32, y: f32) -> Xy {
    Xy { x, y }
}

impl Xy {
    pub const ZERO: Self = xy(0.0, 0.0);

    /// The same across and down.
    pub const fn both(v: f32) -> Self {
        xy(v, v)
    }
    fn each(self, f: impl Fn(f32) -> f32) -> Self {
        xy(f(self.x), f(self.y))
    }
    fn with(self, o: Self, f: impl Fn(f32, f32) -> f32) -> Self {
        xy(f(self.x, o.x), f(self.y, o.y))
    }

    pub fn length(self) -> f32 {
        self.x.hypot(self.y)
    }
    pub fn far_from(self, o: Self) -> f32 {
        (o - self).length()
    }
    /// The same way, 1 long. Nothing has no way and stays nothing.
    pub fn unit(self) -> Self {
        match self.length() {
            0.0 => self,
            length => self / length,
        }
    }
    /// Clockwise, as seen on the screen; 1 is the whole way round.
    pub fn turned(self, part: f32) -> Self {
        let (sin, cos) = (part * std::f32::consts::TAU).sin_cos();
        self * cos - self.turned_left() * sin
    }
    /// A quarter turn to the left, as seen on the screen.
    pub fn turned_left(self) -> Self {
        xy(self.y, -self.x)
    }
}

impl Add for Xy {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        self.with(o, |a, b| a + b)
    }
}
impl Sub for Xy {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        self.with(o, |a, b| a - b)
    }
}
impl AddAssign for Xy {
    fn add_assign(&mut self, o: Self) {
        *self = *self + o;
    }
}
impl Neg for Xy {
    type Output = Self;
    fn neg(self) -> Self {
        self.each(|v| -v)
    }
}
impl Mul<f32> for Xy {
    type Output = Self;
    fn mul(self, k: f32) -> Self {
        self.each(|v| v * k)
    }
}
impl Mul<Xy> for f32 {
    type Output = Xy;
    fn mul(self, v: Xy) -> Xy {
        v * self
    }
}
impl Div<f32> for Xy {
    type Output = Self;
    fn div(self, k: f32) -> Self {
        self.each(|v| v / k)
    }
}

/// Its four edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    /// Without end to all sides.
    pub const ALL: Self = {
        let far = f32::INFINITY;
        Self { left: -far, top: -far, right: far, bottom: far }
    };
    /// Inside out: whatever is joined to it is what comes out.
    pub const NONE: Self = {
        let Self { left, top, right, bottom } = Self::ALL;
        Self { left: right, top: bottom, right: left, bottom: top }
    };

    /// From its left top corner.
    pub fn new(corner: Xy, size: Xy) -> Self {
        Self::corners(corner, corner + size)
    }
    pub fn centred(middle: Xy, size: Xy) -> Self {
        Self::corners(middle, middle).grow_xy(size / 2.0)
    }
    /// From the left top to the right bottom corner.
    pub const fn corners(from: Xy, to: Xy) -> Self {
        Self { left: from.x, top: from.y, right: to.x, bottom: to.y }
    }
    /// The smallest with all `points` in it (`NONE` without any).
    pub fn around(points: &[Xy]) -> Self {
        points.iter().fold(Self::NONE, |all, p| all.union(Self::corners(*p, *p)))
    }

    pub fn width(&self) -> f32 {
        self.right - self.left
    }
    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }
    pub fn size(&self) -> Xy {
        xy(self.width(), self.height())
    }

    pub fn left_top(&self) -> Xy {
        xy(self.left, self.top)
    }
    pub fn right_top(&self) -> Xy {
        xy(self.right, self.top)
    }
    pub fn left_bottom(&self) -> Xy {
        xy(self.left, self.bottom)
    }
    pub fn right_bottom(&self) -> Xy {
        xy(self.right, self.bottom)
    }
    pub fn middle(&self) -> Xy {
        (self.left_top() + self.right_bottom()) / 2.0
    }
    /// The middle of an edge.
    pub fn left_middle(&self) -> Xy {
        xy(self.left, self.middle().y)
    }
    pub fn right_middle(&self) -> Xy {
        xy(self.right, self.middle().y)
    }

    /// No area: an edge alone is none.
    pub fn is_empty(&self) -> bool {
        let some = self.left < self.right && self.top < self.bottom;
        !some
    }
    /// Its edges belong to it.
    pub fn contains(&self, p: Xy) -> bool {
        let (across, down) = (self.left..=self.right, self.top..=self.bottom);
        across.contains(&p.x) && down.contains(&p.y)
    }
    /// They have some area in common.
    pub fn overlaps(&self, o: Self) -> bool {
        !self.intersect(o).is_empty()
    }
    /// What both have in common.
    pub fn intersect(self, o: Self) -> Self {
        Self { left: self.left.max(o.left), top: self.top.max(o.top), right: self.right.min(o.right), bottom: self.bottom.min(o.bottom) }
    }
    /// The smallest around both.
    pub fn union(self, o: Self) -> Self {
        Self { left: self.left.min(o.left), top: self.top.min(o.top), right: self.right.max(o.right), bottom: self.bottom.max(o.bottom) }
    }

    /// Larger by so much on every side.
    pub fn grow(&self, by: f32) -> Self {
        self.grow_xy(Xy::both(by))
    }
    /// Larger at the left and the right by `by.x`, above and below by `by.y`.
    pub fn grow_xy(&self, by: Xy) -> Self {
        Self::corners(self.left_top() - by, self.right_bottom() + by)
    }
    pub fn inset(&self, by: f32) -> Self {
        self.grow(-by)
    }
    pub fn inset_xy(&self, by: Xy) -> Self {
        self.grow_xy(-by)
    }
    pub fn shifted(&self, by: Xy) -> Self {
        Self::corners(self.left_top() + by, self.right_bottom() + by)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rects_combine() {
        let ten = Xy::both(10.0);
        let (a, b) = (Rect::new(Xy::ZERO, ten), Rect::new(Xy::both(5.0), ten));
        assert_eq!(a.intersect(b), Rect::corners(Xy::both(5.0), ten));
        assert_eq!(a.union(b), Rect::corners(Xy::ZERO, Xy::both(15.0)));
        for r in [a, b, Rect::ALL] {
            assert_eq!((r.union(Rect::NONE), r.intersect(Rect::ALL)), (r, r));
            assert!(!Rect::NONE.overlaps(r) && !r.is_empty());
        }
        assert!(Rect::NONE.is_empty());
        // Side by side they share an edge but no pixels.
        assert!(!a.overlaps(a.shifted(xy(10.0, 0.0))) && a.contains(ten));
        assert_eq!(Rect::around(&[xy(3.0, 9.0), xy(7.0, 1.0)]), Rect::corners(xy(3.0, 1.0), xy(7.0, 9.0)));
        assert_eq!(Rect::centred(a.middle(), ten), a);
        assert_eq!(a.grow(2.0).inset_xy(xy(2.0, 0.0)), Rect::corners(xy(0.0, -2.0), xy(10.0, 12.0)));
    }

    #[test]
    fn nothing_has_no_way() {
        assert_eq!(Xy::ZERO.unit(), Xy::ZERO);
        assert_eq!(xy(3.0, 0.0).unit().turned_left(), xy(0.0, -1.0));
        assert!(xy(1.0, 0.0).turned(0.25).far_from(xy(0.0, 1.0)) < 1e-6);
        assert_eq!(xy(1.0, 1.0).far_from(xy(4.0, 5.0)), 5.0);
    }
}
