//! The part of a surface to draw again.

use crate::pixels::PixelRect;

const MOST: usize = 3;
/// To draw a rectangle of its own costs about as much as this many more pixels (a guess).
const OWN: i64 = 64 * 64;

/// A few rectangles, so that two changes far apart do not redraw all between them. They may
/// overlap: each is cleared and drawn by itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    /// Those not used are empty.
    rects: [PixelRect; MOST],
    count: usize,
}

impl Region {
    pub const EMPTY: Self = Self { rects: [PixelRect::EMPTY; MOST], count: 0 };

    pub fn whole(size: (u32, u32)) -> Self {
        PixelRect::whole(size).into()
    }
    pub fn is_whole(&self, size: (u32, u32)) -> bool {
        let whole = PixelRect::whole(size);
        // The whole of a surface with no pixels is the empty region.
        self.rects() == [whole] || (whole.is_empty() && self.is_empty())
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
    pub fn rects(&self) -> &[PixelRect] {
        &self.rects[..self.count]
    }
    /// The smallest rectangle around all.
    pub fn bounds(&self) -> PixelRect {
        self.rects().iter().fold(PixelRect::EMPTY, |a, b| a.union(*b))
    }

    pub fn add(&mut self, mut r: PixelRect) {
        if r.is_empty() {
            return;
        }
        // What it costs to draw both as one.
        let more = |a: &PixelRect, b: &PixelRect| a.union(*b).area() - a.area() - b.area();
        while let Some(i) = (0..self.count).min_by_key(|&i| more(&self.rects[i], &r)) {
            if self.count < MOST && more(&self.rects[i], &r) > OWN {
                break;
            }
            // Larger now, it may reach another one.
            r = r.union(self.rects[i]);
            self.count -= 1;
            self.rects[i] = self.rects[self.count];
            self.rects[self.count] = PixelRect::EMPTY;
        }
        self.rects[self.count] = r;
        self.count += 1;
    }
    pub fn union(mut self, o: &Self) -> Self {
        o.rects().iter().for_each(|r| self.add(*r));
        self
    }
}

impl From<PixelRect> for Region {
    fn from(r: PixelRect) -> Self {
        let mut s = Self::EMPTY;
        s.add(r);
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, w: i32, h: i32) -> PixelRect {
        PixelRect { left, top, right: left + w, bottom: top + h }
    }

    #[test]
    fn the_whole_of_nothing_is_nothing() {
        for size in [(0, 0), (0, 600), (1000, 0)] {
            assert!(Region::whole(size).is_empty());
            assert!(Region::whole(size).is_whole(size), "{size:?}");
            assert!(Region::EMPTY.is_whole(size), "{size:?}");
        }
        assert!(!Region::EMPTY.is_whole((1000, 600)));
        assert!(!Region::whole((1000, 600)).is_whole((0, 600)));
    }

    #[test]
    fn far_ones_stay_apart_and_nothing_is_lost() {
        let (a, b) = (rect(0, 0, 20, 20), rect(900, 500, 20, 20));
        let mut r = Region::from(a);
        r.add(b);
        assert_eq!(r.rects(), [a, b]);
        r.add(rect(22, 0, 20, 20));
        assert_eq!(r.rects().len(), 2, "near ones are one");
        let whole = rect(0, 0, 1000, 600);
        r.add(whole);
        assert_eq!(r, Region::whole((1000, 600)));
        assert!(r.is_whole((1000, 600)));

        let mut seed = 5_u32;
        let mut next = |n: i32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as i32 % n
        };
        for _ in 0..200 {
            let mut r = Region::EMPTY;
            let all: Vec<_> = (0..next(9)).map(|_| rect(next(1000), next(600), 1 + next(200), 1 + next(80))).collect();
            all.iter().for_each(|a| r.add(*a));
            assert!(r.rects().len() <= MOST && all.is_empty() == r.is_empty());
            for a in all {
                assert!(r.rects().iter().any(|r| r.union(a) == *r), "{a:?} is in one of {r:?}");
            }
        }
    }
}
