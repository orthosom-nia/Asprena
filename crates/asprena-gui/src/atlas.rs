//! The one picture all glyphs are kept in.

/// One byte (how much of the texel is covered) per texel. It grows downwards only, so
/// places handed out stay right.
pub struct Atlas {
    width: u32,
    height: u32,
    initial_height: u32,
    max_height: u32,
    pixels: Vec<u8>,
    shelves: Vec<Shelf>,
    /// Rows changed since `take_dirty`.
    dirty: Option<(u32, u32)>,
}

/// A row of glyphs of similar height.
struct Shelf {
    top: u32,
    height: u32,
    used: u32,
}

/// Empty texels around each glyph, so none bleeds into the next.
const GAP: u32 = 1;

impl Atlas {
    pub fn new(width: u32, height: u32, max_height: u32) -> Self {
        let mut a = Self { width, height, initial_height: height, max_height, pixels: Vec::new(), shelves: Vec::new(), dirty: None };
        a.clear();
        a
    }

    /// Forgets every glyph and shrinks back to the initial height.
    pub fn clear(&mut self) {
        self.height = self.initial_height;
        self.pixels.clear();
        self.pixels.resize((self.width * self.height) as usize, 0);
        self.pixels.shrink_to_fit();
        self.shelves.clear();
        self.dirty = Some((0, self.height));
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }
    /// The rows (from, to) to copy to the GPU, once. After growing: all of them.
    pub fn take_dirty(&mut self) -> Option<(u32, u32)> {
        self.dirty.take()
    }

    /// Stores a picture and returns its left top corner, or None when full.
    pub fn add(&mut self, w: u32, h: u32, coverage: &[u8]) -> Option<(u32, u32)> {
        debug_assert_eq!(coverage.len(), (w * h) as usize);
        let (need_w, need_h) = (w + GAP, h + GAP);
        if need_w > self.width {
            return None;
        }
        // The tightest shelf with room; much taller ones are left for taller glyphs.
        let fits = |s: &Shelf| s.height >= need_h && s.height <= need_h + need_h / 2 + 2 && s.used + need_w <= self.width;
        let best = (0..self.shelves.len()).filter(|i| fits(&self.shelves[*i])).min_by_key(|i| self.shelves[*i].height);
        let i = match best {
            Some(i) => i,
            None => {
                let top = self.shelves.last().map_or(0, |s| s.top + s.height);
                // A little headroom lets glyphs of nearly the same height share it.
                let height = need_h.next_multiple_of(4);
                while top + height > self.height {
                    if self.height * 2 > self.max_height {
                        return None;
                    }
                    self.height *= 2;
                    self.pixels.resize((self.width * self.height) as usize, 0);
                    self.dirty = Some((0, self.height));
                }
                self.shelves.push(Shelf { top, height, used: 0 });
                self.shelves.len() - 1
            }
        };
        let s = &mut self.shelves[i];
        let (x, y) = (s.used, s.top);
        s.used += need_w;
        for row in 0..h {
            let to = ((y + row) * self.width + x) as usize;
            let from = (row * w) as usize;
            self.pixels[to..to + w as usize].copy_from_slice(&coverage[from..from + w as usize]);
        }
        if h > 0 {
            self.dirty = Some(self.dirty.map_or((y, y + h), |(a, b)| (a.min(y), b.max(y + h))));
        }
        Some((x, y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_do_not_overlap_and_survive_growing() {
        let mut a = Atlas::new(64, 32, 512);
        a.take_dirty();
        let mut placed = Vec::new();
        for i in 0..60u32 {
            let (w, h) = (5 + i % 7, 6 + i % 9);
            let v = 1 + (i % 250) as u8;
            let (x, y) = a.add(w, h, &vec![v; (w * h) as usize]).expect("room");
            placed.push((x, y, w, h, v));
        }
        assert!(a.size().1 > 32);
        assert_eq!(a.take_dirty(), Some((0, a.size().1)), "all of it after growing");
        assert_eq!(a.take_dirty(), None);
        for (x, y, w, h, v) in placed {
            for ty in y..y + h {
                for tx in x..x + w {
                    assert_eq!(a.pixels()[(ty * 64 + tx) as usize], v);
                }
            }
        }
    }

    #[test]
    fn a_full_atlas_says_so_and_starts_again_when_cleared() {
        let mut a = Atlas::new(32, 32, 64);
        let picture = [9; 100];
        let n = (0..100).take_while(|_| a.add(10, 10, &picture).is_some()).count();
        assert!((8..=12).contains(&n), "{n}");
        assert_eq!(a.size(), (32, 64));
        assert!(a.add(40, 1, &[0; 40]).is_none(), "wider than the atlas");
        a.clear();
        assert_eq!(a.size(), (32, 32));
        assert_eq!(a.pixels().len(), 32 * 32);
        assert!(a.add(10, 10, &picture).is_some());
    }

    #[test]
    fn only_changed_rows_are_dirty() {
        let mut a = Atlas::new(64, 64, 64);
        a.take_dirty();
        let (_, y) = a.add(5, 10, &[1; 50]).unwrap();
        assert_eq!(a.take_dirty(), Some((y, y + 10)));
    }
}
