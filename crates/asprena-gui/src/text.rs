//! Text: from strings to glyph pictures in the shared atlas.
//!
//! The app gives a [`Shaper`] (DirectWrite); [`Text`] keeps what it made: laid-out texts
//! and glyph pictures, one set for every surface.

use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use crate::atlas::Atlas;
use crate::draw::{Glyph, GlyphRun};
use crate::geom::{xy, Rect};
use crate::hash::{Map, Quick};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Family {
    #[default]
    Proportional,
    Monospace,
}

/// Row height for size 1: enough for Japanese in several rows, and little enough for the wrist.
const ROW: f32 = 1.25;

impl Family {
    /// Height of the capitals for size 1 in Yu Gothic UI and Consolas (the app's tests
    /// compare). They stand in the middle of the row, level with icons beside them, whatever
    /// font the other letters come from.
    pub fn capitals(self) -> f32 {
        match self {
            Self::Proportional => 0.7720,
            Self::Monospace => 0.6382,
        }
    }
}

/// How a text is laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub family: Family,
    /// In points. Decides the row height.
    pub size: f32,
    /// Makes the letters larger in rows of the same height (the text size setting).
    pub scale: f32,
    /// In points; infinite for no wrapping.
    pub max_width: f32,
    /// More rows than this are cut and end in "…". 0: no limit.
    pub max_rows: u32,
    /// Break between any two letters, not only between words.
    pub break_anywhere: bool,
}

impl TextStyle {
    pub const fn new(size: f32) -> Self {
        Self { family: Family::Proportional, size, scale: 1.0, max_width: f32::INFINITY, max_rows: 0, break_anywhere: false }
    }
    pub const fn mono(mut self) -> Self {
        self.family = Family::Monospace;
        self
    }
    pub const fn scaled(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }
    pub const fn wrapped(mut self, width: f32) -> Self {
        self.max_width = width;
        self
    }
    /// At most `rows` rows of `width`, broken anywhere, ending in "…" if cut.
    pub const fn clipped(mut self, width: f32, rows: u32) -> Self {
        self.max_width = width;
        self.max_rows = rows;
        self.break_anywhere = true;
        self
    }
}

/// What a [`Shaper`] lays out with, all in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PixelStyle {
    pub family: Family,
    pub size: f32,
    pub row_height: f32,
    /// From the top of a row.
    pub baseline: f32,
    pub max_width: f32,
    pub break_anywhere: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapedGlyph {
    /// The shaper's number for the font.
    pub face: u16,
    pub index: u16,
    /// Where it starts on the baseline, in pixels from the text's left top.
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shaped {
    pub glyphs: Vec<ShapedGlyph>,
    /// Of the widest row, in pixels.
    pub width: f32,
    pub rows: u32,
}

/// Where a glyph starts inside a pixel, in quarters.
const STEPS: f32 = 4.0;

/// A glyph picture to make.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlyphKey {
    pub face: u16,
    pub index: u16,
    /// Whole pixels.
    pub size: u16,
    quarter: u8,
}

impl GlyphKey {
    /// How far right of the pixel's edge it starts.
    pub fn offset(&self) -> f32 {
        f32::from(self.quarter) / STEPS
    }
}

/// How much of each pixel a glyph covers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GlyphImage {
    /// From the start on the baseline to the picture's left top corner.
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub coverage: Vec<u8>,
}

pub trait Shaper {
    fn shape(&mut self, text: &str, style: &PixelStyle) -> Shaped;
    /// Where each letter of a text in one row starts, and where the last one ends.
    fn carets(&mut self, text: &str, style: &PixelStyle) -> Vec<f32> {
        let ends = text.char_indices().map(|(i, _)| i).chain([text.len()]);
        ends.map(|end| if end == 0 { 0.0 } else { self.shape(&text[..end], style).width }).collect()
    }
    /// None for a glyph without a picture (a space).
    fn raster(&mut self, glyph: GlyphKey) -> Option<GlyphImage>;
}

/// A glyph in the atlas.
#[derive(Clone, Copy)]
struct Placed {
    uv: [u16; 4],
    left: i32,
    top: i32,
}

struct Entry {
    text: Box<str>,
    style: TextStyle,
    ppp: f32,
    run: Arc<GlyphRun>,
    used: u64,
}

/// Laid-out texts and glyph pictures, shared by every surface.
pub struct Text {
    pub atlas: Atlas,
    shaper: Box<dyn Shaper>,
    glyphs: Map<GlyphKey, Option<Placed>>,
    runs: Map<u64, Entry>,
    clock: u64,
    generation: u64,
    full: bool,
}

/// Laid-out texts kept. A busy settings page has about 200.
const MAX_RUNS: usize = 1024;

impl Text {
    /// For `Gui::new`.
    pub fn shared(shaper: impl Shaper + 'static) -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(Self::new(Box::new(shaper))))
    }

    pub fn new(shaper: Box<dyn Shaper>) -> Self {
        Self::with_atlas(shaper, Atlas::new(1024, 256, 2048))
    }

    pub fn with_atlas(shaper: Box<dyn Shaper>, atlas: Atlas) -> Self {
        Self { atlas, shaper, glyphs: Map::default(), runs: Map::default(), clock: 0, generation: 0, full: false }
    }

    /// Changes when the glyph pictures moved: runs from before must not be drawn any more.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Call before building any surface. If the atlas ran full (then some glyphs are
    /// missing), starts it again and returns true: every surface has to be built again.
    pub fn begin_frame(&mut self) -> bool {
        if !self.full {
            return false;
        }
        self.full = false;
        self.atlas.clear();
        self.glyphs.clear();
        self.runs.clear();
        self.generation += 1;
        true
    }

    /// `ppp`: pixels per point of the surface.
    pub fn layout(&mut self, text: &str, style: &TextStyle, ppp: f32) -> Arc<GlyphRun> {
        self.clock += 1;
        let key = hash(text, style, ppp);
        if let Some(e) = self.runs.get_mut(&key) {
            if *e.text == *text && e.style == *style && e.ppp == ppp {
                e.used = self.clock;
                return e.run.clone();
            }
        }
        let run = Arc::new(self.make(text, style, ppp));
        if self.runs.len() >= MAX_RUNS {
            // Drop the half not used for longest.
            let mut used: Vec<u64> = self.runs.values().map(|e| e.used).collect();
            let (_, middle, _) = used.select_nth_unstable(MAX_RUNS / 2);
            let middle = *middle;
            self.runs.retain(|_, e| e.used > middle);
        }
        self.runs.insert(key, Entry { text: text.into(), style: *style, ppp, run: run.clone(), used: self.clock });
        run
    }

    /// In points (see `Shaper::carets`).
    pub fn carets(&mut self, text: &str, style: &TextStyle, ppp: f32) -> Arc<[f32]> {
        self.shaper.carets(text, &pixel_style(style, ppp)).into_iter().map(|x| x / ppp).collect()
    }

    fn make(&mut self, text: &str, style: &TextStyle, ppp: f32) -> GlyphRun {
        let px = style.size * ppp;
        let pixel = pixel_style(style, ppp);
        let mut shaped = self.shaper.shape(text, &pixel);
        let cut = style.max_rows > 0 && shaped.rows > style.max_rows;
        if cut {
            shaped = self.cut(text, &pixel, style.max_rows);
        }
        // Larger letters stay in the middle of their row.
        let down = ((style.scale - 1.0) * 0.5 * style.family.capitals() * px).round();
        let mut glyphs = Vec::with_capacity(shaped.glyphs.len());
        for g in &shaped.glyphs {
            // The nearest quarter of a pixel.
            let q = (g.x * STEPS).round();
            let x = (q / STEPS).floor();
            let key = GlyphKey { face: g.face, index: g.index, size: pixel.size as u16, quarter: (q - x * STEPS) as u8 };
            let Some(p) = self.glyph(key) else {
                continue;
            };
            let min = xy(x + p.left as f32, (g.y + down).round() + p.top as f32);
            let size = xy(f32::from(p.uv[2] - p.uv[0]), f32::from(p.uv[3] - p.uv[1]));
            glyphs.push(Glyph { rect: Rect::corners(xy(min.x / ppp, min.y / ppp), xy((min.x + size.x) / ppp, (min.y + size.y) / ppp)), uv: p.uv });
        }
        let size = xy(shaped.width.ceil() / ppp, shaped.rows.max(1) as f32 * pixel.row_height / ppp);
        GlyphRun { cut, ..GlyphRun::new(glyphs, size) }
    }

    /// As much of `text` as fits in `rows` rows with "…" after it.
    fn cut(&mut self, text: &str, style: &PixelStyle, rows: u32) -> Shaped {
        let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
        let mut best = self.shaper.shape("…", style);
        // `lo` letters fit, `hi` do not.
        let (mut lo, mut hi) = (0, ends.len());
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            let shaped = self.shaper.shape(&format!("{}…", &text[..ends[mid]]), style);
            if shaped.rows <= rows {
                best = shaped;
                lo = mid;
            } else {
                hi = mid;
            }
        }
        best
    }

    fn glyph(&mut self, key: GlyphKey) -> Option<Placed> {
        if let Some(p) = self.glyphs.get(&key) {
            return *p;
        }
        let placed = match self.shaper.raster(key) {
            Some(i) if i.width > 0 && i.height > 0 => match self.atlas.add(i.width, i.height, &i.coverage) {
                Some((x, y)) => Some(Placed { uv: [x, y, x + i.width, y + i.height].map(|v| v as u16), left: i.left, top: i.top }),
                None => {
                    self.full = true;
                    None
                }
            },
            _ => None,
        };
        self.glyphs.insert(key, placed);
        placed
    }
}

fn pixel_style(style: &TextStyle, ppp: f32) -> PixelStyle {
    let px = style.size * ppp;
    PixelStyle {
        family: style.family,
        // Whole pixels, for even letters.
        size: (px * style.scale).round().clamp(1.0, 1000.0),
        row_height: (px * ROW).round().max(1.0),
        baseline: (px * 0.5 * (ROW + style.family.capitals())).round(),
        max_width: (style.max_width * ppp).max(1.0),
        break_anywhere: style.break_anywhere,
    }
}

fn hash(text: &str, s: &TextStyle, ppp: f32) -> u64 {
    let mut h = Quick::default();
    text.hash(&mut h);
    s.family.hash(&mut h);
    for v in [s.size, s.scale, s.max_width, ppp] {
        v.to_bits().hash(&mut h);
    }
    (s.max_rows, s.break_anywhere).hash(&mut h);
    h.finish()
}

/// For tests: every letter is a full box, half as wide as the size (as wide as the size
/// for anything but ASCII). Breaks between words or anywhere.
#[derive(Default)]
pub struct FixedWidth;

impl Shaper for FixedWidth {
    fn shape(&mut self, text: &str, style: &PixelStyle) -> Shaped {
        let advance = |c: char| if c.is_ascii() { style.size * 0.5 } else { style.size };
        let mut out = Shaped { rows: 1, ..Default::default() };
        let mut x = 0.0f32;
        let new_row = |x: &mut f32, rows: &mut u32| {
            *x = 0.0;
            *rows += 1;
        };
        for word in text.split_inclusive([' ', '\n']) {
            let w: f32 = word.trim_end().chars().map(advance).sum();
            if !style.break_anywhere && x > 0.0 && x + w > style.max_width {
                new_row(&mut x, &mut out.rows);
            }
            for c in word.chars() {
                if c == '\n' {
                    new_row(&mut x, &mut out.rows);
                    continue;
                }
                let a = advance(c);
                if c != ' ' {
                    if x > 0.0 && x + a > style.max_width {
                        new_row(&mut x, &mut out.rows);
                    }
                    let y = (out.rows - 1) as f32 * style.row_height + style.baseline;
                    out.glyphs.push(ShapedGlyph { face: 0, index: c as u32 as u16, x, y });
                }
                x += a;
                out.width = out.width.max(x);
            }
        }
        out
    }

    fn raster(&mut self, g: GlyphKey) -> Option<GlyphImage> {
        let height = u32::from(g.size);
        let width = if g.index < 128 { (height / 2).max(1) } else { height };
        Some(GlyphImage { left: 0, top: -(height as i32), width, height, coverage: vec![255; (width * height) as usize] })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text() -> Text {
        Text::new(Box::new(FixedWidth))
    }

    #[test]
    fn rows_fit_their_letters_and_lie_on_pixels() {
        let mut t = text();
        // Size, pixels per point, height and baseline in points.
        for (size, ppp, height, baseline) in [(14.0, 1.0, 18.0, 14.0), (12.0, 1.0, 15.0, 12.0), (24.0, 1.0, 30.0, 24.0), (13.0, 2.0, 16.5, 13.0), (30.0, 2.0, 37.5, 30.5)] {
            let r = t.layout("A", &TextStyle::new(size), ppp);
            assert_eq!((r.size.y, r.glyphs[0].rect.bottom), (height, baseline), "{size} at {ppp}");
            let middle = baseline - 0.5 * size * Family::Proportional.capitals();
            assert!((middle - 0.5 * height).abs() <= 0.8 / ppp, "capitals are in the middle");
        }
        assert_eq!(t.layout("", &TextStyle::new(14.0), 1.0).size, xy(0.0, 18.0));
        assert_eq!(t.layout("a\nb", &TextStyle::new(14.0), 1.0).size.y, 36.0);
    }

    #[test]
    fn the_text_size_setting_keeps_the_rows() {
        let mut t = text();
        let normal = t.layout("AB", &TextStyle::new(14.0), 1.0);
        let large = t.layout("AB", &TextStyle::new(14.0).scaled(1.25), 1.0);
        assert_eq!(large.size.y, normal.size.y);
        assert!(large.size.x > normal.size.x);
        assert!(large.glyphs[0].rect.bottom > normal.glyphs[0].rect.bottom);
    }

    #[test]
    fn same_text_is_laid_out_once() {
        let mut t = text();
        let s = TextStyle::new(14.0);
        let a = t.layout("設定 12", &s, 1.0);
        assert!(Arc::ptr_eq(&a, &t.layout("設定 12", &s, 1.0)));
        assert!(!Arc::ptr_eq(&a, &t.layout("設定 12", &s, 2.0)));
        assert!(!Arc::ptr_eq(&a, &t.layout("設定 12", &s.mono(), 1.0)));
        assert!(!Arc::ptr_eq(&a, &t.layout("設定 12", &s.wrapped(20.0), 1.0)));
        // Old ones go, recent ones stay.
        for i in 0..3 * MAX_RUNS {
            t.layout(&i.to_string(), &s, 1.0);
            t.layout("recent", &s, 1.0);
        }
        assert!(t.runs.len() <= MAX_RUNS);
        assert!(t.runs.values().any(|e| &*e.text == "recent") && !t.runs.values().any(|e| &*e.text == "設定 12"));
    }

    #[test]
    fn long_text_is_cut_with_an_ellipsis() {
        let mut t = text();
        // 10 letters of 7 px in a row of 70.
        let s = TextStyle::new(14.0).clipped(70.0, 1);
        assert_eq!(t.layout("1234567890", &s, 1.0).glyphs.len(), 10, "just fits");
        let cut = t.layout("12345678901", &s, 1.0);
        // "…" is 14 px wide here: 8 letters and it.
        assert_eq!(cut.glyphs.len(), 9);
        assert!(cut.size.x <= 70.0);
        assert_eq!(cut.size.y, 18.0);
        let two = t.layout(&"あ".repeat(40), &TextStyle::new(14.0).clipped(70.0, 2), 1.0);
        assert_eq!((two.glyphs.len(), two.size.y), (10, 36.0));
        // A line break counts as a row.
        assert_eq!(t.layout("ab\ncd", &s, 1.0).glyphs.len(), 3);
        // No room at all: only the ellipsis.
        assert_eq!(t.layout("abc", &TextStyle::new(14.0).clipped(1.0, 1), 1.0).glyphs.len(), 1);
    }

    #[test]
    fn a_full_atlas_starts_again() {
        let mut t = Text::with_atlas(Box::new(FixedWidth), Atlas::new(64, 64, 64));
        let s = TextStyle::new(20.0);
        assert!(!t.begin_frame());
        t.layout("abcdefghijklmnopqrstuvwxyz", &s, 1.0);
        assert!(t.begin_frame(), "ran full");
        assert_eq!(t.generation(), 1);
        assert_eq!(t.layout("abc", &s, 1.0).glyphs.len(), 3);
        assert!(!t.begin_frame());
    }
}
