//! Where the next thing goes. A part is a space that is filled from one side: each thing
//! takes its piece off what is left, and nothing is ever moved afterwards.

use crate::geom::{xy, Xy, Rect};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    /// Left or top.
    #[default]
    Min,
    Center,
    /// Right or bottom.
    Max,
}

impl Align {
    /// Where something of `size` starts between `from` and `to`.
    fn start(self, size: f32, from: f32, to: f32) -> f32 {
        match self {
            Self::Min => from,
            Self::Center => from + 0.5 * (to - from - size),
            Self::Max => to - size,
        }
    }
}

/// `size` inside `outer`, aligned across and down.
pub fn align_in(size: Xy, outer: Rect, across: Align, down: Align) -> Rect {
    Rect::new(xy(across.start(size.x, outer.left, outer.right), down.start(size.y, outer.top, outer.bottom)), size)
}

/// From which side a part is filled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fill {
    /// One below the other.
    Down,
    /// One above the other, from the lower end.
    Up,
    /// A row. All things in it have the same middle line.
    Right,
    /// The same from its right end.
    Left,
    /// A row that goes on below when it is full.
    Lines,
}

/// Sizes that differ less are the same but for rounding.
pub(crate) const SAME: f32 = 0.05;

/// How far a part is filled.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pen {
    fill: Fill,
    /// What is left. Things that do not fit stick out.
    left: Rect,
    /// Where the first thing went.
    start: Xy,
    /// What is taken: from the start to the furthest sides.
    used: Rect,
    /// The height of a row; its things are in the middle of it.
    line: f32,
    /// The least height of a row, or that of its highest thing.
    height: f32,
    /// Things below each other become as wide as the part.
    pub wide: bool,
}

impl Pen {
    /// `line`: how high a row is, as far as known; it will be at least `least`.
    pub fn new(fill: Fill, room: Rect, line: f32, least: f32) -> Self {
        let start = match fill {
            Fill::Down | Fill::Right | Fill::Lines => room.left_top(),
            Fill::Up => room.left_bottom(),
            Fill::Left => room.right_top(),
        };
        Self { fill, left: room, start, used: Rect::corners(start, start), line: line.max(least), height: least, wide: false }
    }

    pub fn is_row(&self) -> bool {
        matches!(self.fill, Fill::Right | Fill::Left | Fill::Lines)
    }
    /// Things go where they go whatever size they turn out to have.
    pub fn is_steady(&self) -> bool {
        self.fill == Fill::Down
    }

    /// The space that is left, never less than nothing. That of a row is as high as the row;
    /// `Lines` offer a whole line.
    pub fn room(&self) -> Rect {
        let mut r = self.left;
        if self.is_row() {
            r.bottom = r.top + self.line;
        }
        if self.fill == Fill::Lines {
            r.left = self.start.x;
        }
        Rect::corners(r.left_top(), xy(r.right.max(r.left), r.bottom.max(r.top)))
    }
    /// How far down things may reach, also in a row.
    pub fn bottom(&self) -> f32 {
        self.left.bottom
    }

    /// What was put in so far.
    pub fn used(&self) -> Rect {
        let mut r = self.used;
        match self.fill {
            Fill::Right | Fill::Left => r.bottom = self.start.y + self.height,
            Fill::Lines => r.bottom = self.left.top + self.line,
            Fill::Down | Fill::Up => {}
        }
        r
    }

    /// The place for something of `size`. It is taken by `take`.
    pub fn next(&mut self, size: Xy, gap: Xy) -> Rect {
        let Self { left, line, .. } = *self;
        if self.fill == Fill::Lines {
            let begun = left.left > self.start.x + SAME;
            if begun && (size.x > left.width() + SAME || size.y > line + SAME) {
                (self.left.left, self.left.top) = (self.start.x, left.top + line + gap.y);
                self.line = self.height;
                return self.next(size, gap);
            }
            // Only the first of a line makes it higher, so all are in its middle.
            self.line = line.max(size.y);
        }
        let middle = left.top + 0.5 * (self.line - size.y);
        let wide = if self.wide { size.x.max(left.width()) } else { size.x };
        let min = match self.fill {
            Fill::Down => left.left_top(),
            Fill::Up => xy(left.left, left.bottom - size.y),
            Fill::Right | Fill::Lines => xy(left.left, middle),
            Fill::Left => xy(left.right - size.x, middle),
        };
        Rect::new(min, if self.is_row() { size } else { xy(wide, size.y) })
    }

    /// The next thing comes after `r`.
    pub fn take(&mut self, r: Rect, gap: Xy) {
        self.used = self.used.union(r);
        match self.fill {
            Fill::Down => self.left.top = r.bottom + gap.y,
            Fill::Up => self.left.bottom = r.top - gap.y,
            Fill::Right | Fill::Lines => self.left.left = r.right + gap.x,
            Fill::Left => self.left.right = r.left - gap.x,
        }
        if matches!(self.fill, Fill::Right | Fill::Left) {
            self.height = self.height.max(r.height());
        }
    }

    pub fn add_space(&mut self, amount: f32) {
        match self.fill {
            Fill::Down => self.left.top += amount,
            Fill::Up => self.left.bottom -= amount,
            Fill::Right | Fill::Lines => self.left.left += amount,
            Fill::Left => self.left.right -= amount,
        }
        let reached = match self.fill {
            Fill::Up => self.left.left_bottom(),
            Fill::Left => self.left.right_top(),
            Fill::Down | Fill::Right | Fill::Lines => self.left.left_top(),
        };
        self.used = self.used.union(Rect::corners(reached, reached));
    }

    /// What is left gets this wide.
    pub fn set_width(&mut self, width: f32) {
        self.left.right = self.left.left + width;
    }
    /// At least so much counts as taken, from the side filling starts.
    pub fn reach(&mut self, width: f32) {
        if self.fill == Fill::Left {
            self.used.left = self.used.left.min(self.start.x - width);
        } else {
            self.used.right = self.used.right.max(self.start.x + width);
        }
    }

    /// What is left, filled from the other end.
    pub fn other_end(&self) -> Self {
        let fill = if self.is_row() { Fill::Left } else { Fill::Up };
        debug_assert!(matches!(self.fill, Fill::Right | Fill::Down), "only a row and what goes down have an end to start from");
        Self::new(fill, self.left, self.line, 0.0)
    }
    /// Goes on in front of what `end` took.
    pub fn take_end(&mut self, end: &Self, gap: Xy) {
        if end.used == Rect::corners(end.start, end.start) {
            return;
        }
        match end.fill {
            Fill::Left => self.left.right = end.used.left - gap.x,
            _ => self.left.bottom = end.used.top - gap.y,
        }
        self.height = self.height.max(end.height);
        self.used = self.used.union(end.used);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAP: Xy = xy(8.0, 6.0);

    fn pen(fill: Fill, line: f32) -> Pen {
        Pen::new(fill, Rect::new(xy(10.0, 20.0), xy(200.0, 100.0)), line, 0.0)
    }
    fn put(p: &mut Pen, x: f32, y: f32) -> Rect {
        let r = p.next(xy(x, y), GAP);
        p.take(r, GAP);
        r
    }

    /// Whatever comes, things keep their size, their distance and their order.
    #[test]
    fn things_never_overlap() {
        let mut seed = 7_u32;
        let mut random = |below: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) % below
        };
        for round in 0..2000 {
            let fill = [Fill::Down, Fill::Up, Fill::Right, Fill::Left, Fill::Lines][round % 5];
            let mut p = pen(fill, 30.0);
            let mut all: Vec<Rect> = Vec::new();
            for _ in 0..1 + random(8) {
                let size = xy(1.0 + random(120) as f32, 1.0 + random(60) as f32);
                let r = put(&mut p, size.x, size.y);
                assert!((r.size() - size).length() < 0.01);
                for (o, near) in all.iter().rev().zip([true].into_iter().chain(std::iter::repeat(false))) {
                    let apart = [r.left - o.right, o.left - r.right, r.top - o.bottom, o.top - r.bottom].into_iter().fold(f32::MIN, f32::max);
                    assert!(apart > 5.9, "{fill:?}: {o:?} and {r:?}");
                    assert!(!near || fill == Fill::Lines || apart < 8.1, "{fill:?}: {o:?} and {r:?}");
                }
                all.push(r);
                let used = p.used();
                let holds = |o: &Rect| o.left >= used.left - 0.01 && o.right <= used.right + 0.01;
                assert!(all.iter().all(holds));
                assert!(p.is_row() || all.iter().all(|o| o.top >= used.top - 0.01 && o.bottom <= used.bottom + 0.01));
            }
        }
    }

    #[test]
    fn a_row_has_one_middle_line() {
        let mut p = pen(Fill::Right, 40.0);
        let (a, b) = (put(&mut p, 30.0, 10.0), put(&mut p, 30.0, 40.0));
        let mut end = p.other_end();
        let (c, d) = (put(&mut end, 20.0, 24.0), put(&mut end, 20.0, 6.0));
        for r in [a, b, c, d] {
            assert_eq!(r.middle().y, 40.0);
        }
        assert_eq!((c.right, d.right), (210.0, 182.0));
        p.take_end(&end, GAP);
        // Between b (to 78) and d (from 162).
        assert_eq!((p.room().left, p.room().right), (86.0, 154.0));
        assert_eq!(p.used(), Rect::corners(xy(10.0, 20.0), xy(210.0, 60.0)));
    }

    #[test]
    fn reaching_from_the_right_end_goes_left() {
        // `reach` counts at least so much width as taken, from the side filling starts.
        let mut p = pen(Fill::Left, 30.0);
        p.reach(50.0);
        assert_eq!((p.used().left, p.used().right), (160.0, 210.0));
        let mut p = pen(Fill::Right, 30.0);
        p.reach(50.0);
        assert_eq!((p.used().left, p.used().right), (10.0, 60.0));
    }

    #[test]
    fn an_empty_end_takes_nothing() {
        for fill in [Fill::Down, Fill::Right] {
            let mut p = pen(fill, 30.0);
            let before = p.room();
            let end = p.other_end();
            p.take_end(&end, GAP);
            assert_eq!(p.room(), before);
        }
    }

    #[test]
    fn a_full_line_goes_on_below() {
        let mut p = Pen::new(Fill::Lines, Rect::new(Xy::ZERO, xy(100.0, 500.0)), 30.0, 30.0);
        assert_eq!(put(&mut p, 60.0, 20.0).left_top(), xy(0.0, 5.0));
        assert_eq!(put(&mut p, 32.0, 30.0).left_top(), xy(68.0, 0.0), "just fits");
        assert_eq!(put(&mut p, 10.0, 10.0).left_top(), xy(0.0, 46.0));
        // Higher than a line: it starts one, and the next is in the middle of that.
        assert_eq!(put(&mut p, 20.0, 50.0).left_top(), xy(0.0, 72.0));
        assert_eq!(put(&mut p, 20.0, 10.0).left_top(), xy(28.0, 92.0));
        assert_eq!(p.used().bottom, 122.0);
        // Too wide for any line, it is not sent on and on.
        assert_eq!(put(&mut p, 300.0, 30.0).left_top(), xy(0.0, 128.0));
        assert_eq!(p.used().bottom, 158.0);
    }
}
