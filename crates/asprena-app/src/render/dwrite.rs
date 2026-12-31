//! Text for asprena-gui, from DirectWrite and the fonts Windows has: Yu Gothic UI, as
//! Windows draws Japanese (Consolas where letters must line up), and for what it lacks the
//! font Windows picks. Latin and Japanese from one font sit on one line and match in size;
//! Segoe UI's capitals beside Yu Gothic's square kana looked wide and off the line.
//!
//! Grey edges only: ClearType's colours look wrong on a panel seen at an angle. Glyphs are
//! fitted to whole pixels up and down only: unfitted, small letters smear thin and faint on
//! low-resolution monitors; fitted across too (GDI style), small Latin letters crowd
//! unevenly. The shader thickens the grey edges of light letters.

use std::collections::HashMap;
use std::ffi::c_void;

use asprena_gui::text::{Family, GlyphImage, GlyphKey, PixelStyle, Shaped, ShapedGlyph, Shaper};
use windows::core::{w, Interface, Result, GUID, HRESULT, IUnknown, IUnknown_Vtbl};
use windows::core::BOOL;
use windows::Win32::Foundation::{E_NOINTERFACE, S_OK};
use windows::Win32::Graphics::DirectWrite::*;

pub struct DirectWrite {
    factory: IDWriteFactory2,
    /// No ligatures: Yu Gothic UI joins "fi", and a cursor could not stand between them.
    plain: IDWriteTypography,
    /// By family, size and breaking.
    formats: HashMap<(Family, u32, bool), IDWriteTextFormat>,
    /// `ShapedGlyph::face` counts in here.
    faces: Vec<IDWriteFontFace>,
}

impl DirectWrite {
    pub fn new() -> Result<Self> {
        let factory: IDWriteFactory2 = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let plain = unsafe { factory.CreateTypography()? };
        unsafe { plain.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_STANDARD_LIGATURES, parameter: 0 })? };
        Ok(Self { factory, plain, formats: HashMap::new(), faces: Vec::new() })
    }

    unsafe fn layout(&self, text: &[u16], format: &IDWriteTextFormat, family: Family, width: f32, height: f32) -> Result<IDWriteTextLayout> {
        let layout = self.factory.CreateTextLayout(text, format, width, height)?;
        layout.SetTypography(&self.plain, DWRITE_TEXT_RANGE { startPosition: 0, length: u32::MAX })?;
        // Japanese fonts draw the backslash as a yen sign, and paths have
        // many. Consolas draws it right, and Segoe UI's proportional width
        // would break the monospace alignment, so only proportional text
        // gets the swap.
        if family == Family::Proportional {
            for (i, _) in text.iter().enumerate().filter(|(_, &c)| c == u16::from(b'\\')) {
                layout.SetFontFamilyName(w!("Segoe UI"), DWRITE_TEXT_RANGE { startPosition: i as u32, length: 1 })?;
            }
        }
        Ok(layout)
    }

    fn format(&mut self, s: &PixelStyle) -> Result<IDWriteTextFormat> {
        let key = (s.family, s.size.to_bits(), s.break_anywhere);
        if let Some(f) = self.formats.get(&key) {
            return Ok(f.clone());
        }
        let name = match s.family {
            Family::Proportional => w!("Yu Gothic UI"),
            Family::Monospace => w!("Consolas"),
        };
        unsafe {
            // The language decides which font draws the characters Japanese and Chinese
            // share.
            let f = self.factory.CreateTextFormat(name, None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, s.size, w!("ja-jp"))?;
            f.SetWordWrapping(if s.break_anywhere { DWRITE_WORD_WRAPPING_CHARACTER } else { DWRITE_WORD_WRAPPING_EMERGENCY_BREAK })?;
            // Bound the cache; a format is cheap to recreate on demand.
            if self.formats.len() >= 256 {
                self.formats.clear();
            }
            self.formats.insert(key, f.clone());
            Ok(f)
        }
    }

    fn try_shape(&mut self, text: &str, s: &PixelStyle) -> Result<Shaped> {
        let format = self.format(s)?;
        let text: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let layout = self.layout(&text, &format, s.family, s.max_width.min(1e6), 1e6)?;
            // The same rows whichever fonts are in them.
            layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, s.row_height, s.baseline)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            let mut collect = Collector { vtable: &VTABLE, faces: &mut self.faces, glyphs: Vec::new() };
            let this = (&raw mut collect).cast::<c_void>();
            if let Some(renderer) = IDWriteTextRenderer::from_raw_borrowed(&this) {
                layout.Draw(None, renderer, 0.0, 0.0)?;
            }
            Ok(Shaped { glyphs: collect.glyphs, width: m.widthIncludingTrailingWhitespace.min(s.max_width), rows: m.lineCount })
        }
    }

    fn try_carets(&mut self, text: &str, s: &PixelStyle) -> Result<Vec<f32>> {
        let format = self.format(s)?;
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut carets = Vec::new();
        unsafe {
            let layout = self.layout(&units, &format, s.family, 1e6, 1e6)?;
            let mut unit = 0;
            for size in text.chars().map(char::len_utf16).chain([0]) {
                let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
                layout.HitTestTextPosition(unit, false, &mut x, &mut y, &mut m)?;
                carets.push(x);
                unit += size as u32;
            }
        }
        Ok(carets)
    }

    fn try_raster(&self, g: GlyphKey) -> Result<Option<GlyphImage>> {
        let Some(face) = self.faces.get(usize::from(g.face)) else {
            return Ok(None);
        };
        let (index, advance, offset) = (g.index, 0.0f32, DWRITE_GLYPH_OFFSET::default());
        let mut run = DWRITE_GLYPH_RUN {
            fontFace: std::mem::ManuallyDrop::new(Some(face.clone())),
            fontEmSize: f32::from(g.size),
            glyphCount: 1,
            glyphIndices: &index,
            glyphAdvances: &advance,
            glyphOffsets: &offset,
            isSideways: false.into(),
            bidiLevel: 0,
        };
        unsafe {
            let analysis = self.factory.CreateGlyphRunAnalysis(
                &run,
                None,
                DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                DWRITE_MEASURING_MODE_NATURAL,
                DWRITE_GRID_FIT_MODE_ENABLED,
                DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE,
                g.offset(),
                0.0,
            );
            std::mem::ManuallyDrop::drop(&mut run.fontFace);
            let analysis = analysis?;
            // One byte per pixel; with grey antialiasing it holds shades, whatever its name.
            let kind = DWRITE_TEXTURE_ALIASED_1x1;
            let r = analysis.GetAlphaTextureBounds(kind)?;
            let (width, height) = ((r.right - r.left).max(0) as u32, (r.bottom - r.top).max(0) as u32);
            if width == 0 || height == 0 {
                // A space. CreateAlphaTexture fails on it.
                return Ok(None);
            }
            let mut coverage = vec![0; width as usize * height as usize];
            analysis.CreateAlphaTexture(kind, &r, &mut coverage)?;
            Ok(Some(GlyphImage { left: r.left, top: r.top, width, height, coverage }))
        }
    }
}

impl Shaper for DirectWrite {
    fn shape(&mut self, text: &str, style: &PixelStyle) -> Shaped {
        self.try_shape(text, style).unwrap_or_else(|e| {
            log::warn!("text layout: {e}");
            Shaped { rows: 1, ..Default::default() }
        })
    }

    fn carets(&mut self, text: &str, style: &PixelStyle) -> Vec<f32> {
        self.try_carets(text, style).unwrap_or_else(|e| {
            log::warn!("text cursor: {e}");
            vec![0.0; text.chars().count() + 1]
        })
    }

    fn raster(&mut self, glyph: GlyphKey) -> Option<GlyphImage> {
        self.try_raster(glyph).unwrap_or_else(|e| {
            log::warn!("glyph {glyph:?}: {e}");
            None
        })
    }
}

/// Takes the glyphs of a layout instead of drawing them: an IDWriteTextRenderer that lives
/// on the stack during `IDWriteTextLayout::Draw`, which does not keep it.
#[repr(C)]
struct Collector<'a> {
    vtable: *const IDWriteTextRenderer_Vtbl,
    faces: &'a mut Vec<IDWriteFontFace>,
    glyphs: Vec<ShapedGlyph>,
}

static VTABLE: IDWriteTextRenderer_Vtbl = IDWriteTextRenderer_Vtbl {
    base__: IDWritePixelSnapping_Vtbl {
        base__: IUnknown_Vtbl { QueryInterface: query_interface, AddRef: count, Release: count },
        IsPixelSnappingDisabled: snapping_disabled,
        GetCurrentTransform: transform,
        GetPixelsPerDip: pixels_per_dip,
    },
    DrawGlyphRun: glyph_run,
    DrawUnderline: underline,
    DrawStrikethrough: strikethrough,
    DrawInlineObject: inline_object,
};

unsafe extern "system" fn query_interface(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let known = [IUnknown::IID, IDWritePixelSnapping::IID, IDWriteTextRenderer::IID].contains(&*iid);
    *out = if known { this } else { std::ptr::null_mut() };
    if known {
        S_OK
    } else {
        E_NOINTERFACE
    }
}

/// The stack owns it, not a count.
unsafe extern "system" fn count(_: *mut c_void) -> u32 {
    1
}

/// Positions stay as laid out (`Text` rounds them).
unsafe extern "system" fn snapping_disabled(_: *mut c_void, _: *const c_void, out: *mut BOOL) -> HRESULT {
    *out = true.into();
    S_OK
}

unsafe extern "system" fn transform(_: *mut c_void, _: *const c_void, out: *mut DWRITE_MATRIX) -> HRESULT {
    *out = DWRITE_MATRIX { m11: 1.0, m22: 1.0, ..Default::default() };
    S_OK
}

unsafe extern "system" fn pixels_per_dip(_: *mut c_void, _: *const c_void, out: *mut f32) -> HRESULT {
    *out = 1.0;
    S_OK
}

unsafe extern "system" fn glyph_run(
    this: *mut c_void,
    _: *const c_void,
    x: f32,
    y: f32,
    _: DWRITE_MEASURING_MODE,
    run: *const DWRITE_GLYPH_RUN,
    _: *const DWRITE_GLYPH_RUN_DESCRIPTION,
    _: *mut c_void,
) -> HRESULT {
    let me = &mut *this.cast::<Collector>();
    let run = &*run;
    let (Some(font), n) = (run.fontFace.as_ref(), run.glyphCount as usize) else {
        return S_OK;
    };
    if n == 0 || run.glyphIndices.is_null() {
        return S_OK;
    }
    let face = match me.faces.iter().position(|f| same_font(f, font)) {
        Some(i) => i,
        None => {
            if me.faces.len() > usize::from(u16::MAX) {
                // Dropping the run beats truncating the index onto the
                // wrong font (ShapedGlyph::face is a u16).
                return S_OK;
            }
            me.faces.push(font.clone());
            me.faces.len() - 1
        }
    };
    let indices = std::slice::from_raw_parts(run.glyphIndices, n);
    // Right to left: each glyph lies left of the pen.
    let back = run.bidiLevel % 2 == 1;
    let mut pen = x;
    for i in 0..n {
        let o = if run.glyphOffsets.is_null() { DWRITE_GLYPH_OFFSET::default() } else { *run.glyphOffsets.add(i) };
        let adv = glyph_advance(run.glyphAdvances, i);
        if back {
            pen -= adv;
        }
        let dx = if back { -o.advanceOffset } else { o.advanceOffset };
        me.glyphs.push(ShapedGlyph { face: face as u16, index: indices[i], x: pen + dx, y: y - o.ascenderOffset });
        if !back {
            pen += adv;
        }
    }
    S_OK
}

/// DirectWrite may pass a null `glyphAdvances` pointer, meaning zero advance.
unsafe fn glyph_advance(advances: *const f32, index: usize) -> f32 {
    if advances.is_null() {
        0.0
    } else {
        *advances.add(index)
    }
}

/// DirectWrite may hand out a new object for the same font.
fn same_font(a: &IDWriteFontFace, b: &IDWriteFontFace) -> bool {
    a == b
        || match (a.cast::<IDWriteFontFace5>(), b.cast::<IDWriteFontFace5>()) {
            (Ok(a), Ok(b)) => unsafe { a.Equals(&b).as_bool() },
            _ => false,
        }
}

unsafe extern "system" fn underline(_: *mut c_void, _: *const c_void, _: f32, _: f32, _: *const DWRITE_UNDERLINE, _: *mut c_void) -> HRESULT {
    S_OK
}

unsafe extern "system" fn strikethrough(_: *mut c_void, _: *const c_void, _: f32, _: f32, _: *const DWRITE_STRIKETHROUGH, _: *mut c_void) -> HRESULT {
    S_OK
}

unsafe extern "system" fn inline_object(_: *mut c_void, _: *const c_void, _: f32, _: f32, _: *mut c_void, _: BOOL, _: BOOL, _: *mut c_void) -> HRESULT {
    S_OK
}

#[cfg(test)]
mod tests {
    use super::*;
    use asprena_gui::text::{Text, TextStyle};

    #[test]
    fn cursors_stand_between_letters() {
        let (mut t, style) = (text(), TextStyle::new(14.0));
        for words in ["AV fi 日本語 x ", ""] {
            let (c, letters) = (t.carets(words, &style, 1.0), words.chars().count());
            assert_eq!((c.len(), c[0]), (letters + 1, 0.0));
            assert!(c.windows(2).all(|c| c[0] < c[1]), "{c:?}");
            assert!((c[letters] - t.layout(words, &style, 1.0).size.x).abs() <= 1.0);
        }
    }

    fn text() -> Text {
        Text::new(Box::new(DirectWrite::new().unwrap()))
    }

    fn families(d: &DirectWrite) -> Vec<String> {
        d.faces
            .iter()
            .map(|f| unsafe {
                let names = f.cast::<IDWriteFontFace3>().unwrap().GetFamilyNames().unwrap();
                let mut i = 0;
                let mut found = BOOL::default();
                names.FindLocaleName(w!("en-us"), &mut i, &mut found).unwrap();
                let mut buf = vec![0; names.GetStringLength(i).unwrap() as usize + 1];
                names.GetString(i, &mut buf).unwrap();
                String::from_utf16_lossy(&buf[..buf.len() - 1])
            })
            .collect()
    }

    fn style(family: Family, max_width: f32) -> PixelStyle {
        PixelStyle { family, size: 14.0, row_height: 16.0, baseline: 13.0, max_width, break_anywhere: false }
    }

    /// `Family::capitals` holds what the fonts say themselves.
    #[test]
    fn capitals_are_as_high_as_in_the_fonts() {
        for (family, name) in [(Family::Proportional, w!("Yu Gothic UI")), (Family::Monospace, w!("Consolas"))] {
            let m = unsafe {
                let (mut fonts, mut i, mut found) = (None, 0, BOOL::default());
                let d = DirectWrite::new().unwrap();
                d.factory.GetSystemFontCollection(&mut fonts, false).unwrap();
                let fonts = fonts.unwrap();
                fonts.FindFamilyName(name, &mut i, &mut found).unwrap();
                let font = fonts.GetFontFamily(i).unwrap().GetFirstMatchingFont(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL).unwrap();
                let mut m = DWRITE_FONT_METRICS::default();
                font.GetMetrics(&mut m);
                m
            };
            let font = f32::from(m.capHeight) / f32::from(m.designUnitsPerEm);
            assert!((font - family.capitals()).abs() < 0.001, "{family:?}: {font}");
        }
    }

    #[test]
    fn japanese_and_latin_come_from_windows_fonts() {
        let mut d = DirectWrite::new().unwrap();
        let s = d.shape("Asprena 設定 12:34", &style(Family::Proportional, f32::INFINITY));
        assert_eq!((s.glyphs.len(), s.rows), (16, 1));
        assert_eq!(families(&d), ["Yu Gothic UI"]);
        // Again, and in another size: no new fonts.
        d.shape("表示 ABC", &PixelStyle { size: 20.0, ..style(Family::Proportional, f32::INFINITY) });
        assert_eq!(d.faces.len(), 1);
        d.shape("ABC", &style(Family::Monospace, f32::INFINITY));
        assert_eq!(families(&d)[1], "Consolas");
        // Every glyph left to right on the first baseline.
        assert!(s.glyphs.iter().all(|g| g.y == 13.0) && s.glyphs.windows(2).all(|w| w[0].x < w[1].x));
        assert!(s.glyphs.iter().all(|g| g.index != 0), "a glyph is missing");
        d.shape(r"C:\a", &style(Family::Proportional, f32::INFINITY));
        assert_eq!(families(&d)[2], "Segoe UI", "a backslash, not a yen sign");
    }

    #[test]
    fn glyphs_are_shades_of_grey() {
        let mut d = DirectWrite::new().unwrap();
        d.shape("あ", &style(Family::Proportional, f32::INFINITY));
        let mut t = text();
        let r = t.layout("あA g", &TextStyle::new(14.0), 1.0);
        assert_eq!(r.glyphs.len(), 3, "the space has no picture");
        let shades: std::collections::BTreeSet<u8> = t.atlas.pixels().iter().copied().collect();
        assert!(shades.len() > 8, "{shades:?}");
        // The letters stand on the baseline; only "g" hangs below.
        assert!(r.glyphs[1].rect.bottom == 14.0 && r.glyphs[2].rect.bottom > 14.0);
        assert!(r.ink.top >= 0.0 && r.ink.bottom <= r.size.y + 1.0, "{r:?}");
    }

    #[test]
    fn monospace_lines_up() {
        let mut d = DirectWrite::new().unwrap();
        let s = d.shape("iiWW00", &style(Family::Monospace, f32::INFINITY));
        let step = s.glyphs[1].x - s.glyphs[0].x;
        assert!(s.glyphs.windows(2).all(|w| (w[1].x - w[0].x - step).abs() < 0.01));
    }

    #[test]
    fn monospace_keeps_its_backslash_in_consolas() {
        let mut d = DirectWrite::new().unwrap();
        d.shape(r"C:\a", &style(Family::Monospace, f32::INFINITY));
        assert_eq!(families(&d), ["Consolas"], "no Segoe UI swap in monospace");
    }

    #[test]
    fn wraps_and_cuts() {
        let mut t = text();
        let long = "日本語の長い文章を折り返す。Wrap this text too.";
        let r = t.layout(long, &TextStyle::new(14.0).wrapped(90.0), 1.0);
        assert!(r.size.x <= 90.0 && r.size.y >= 4.0 * 18.0 && r.size.y % 18.0 == 0.0, "{:?}", r.size);
        let two = t.layout(long, &TextStyle::new(14.0).clipped(90.0, 2), 1.0);
        assert_eq!(two.size.y, 36.0);
        assert!(two.size.x <= 90.0 && two.glyphs.len() < r.glyphs.len());
        let one = t.layout("C:\\Users\\someone\\a_very_long_name_without_spaces", &TextStyle::new(12.0).clipped(120.0, 1), 2.0);
        assert!(one.size.x <= 120.0 && one.size.x > 100.0 && one.size.y == 15.0, "{:?}", one.size);
        // Laid out again in the width it asked for, it still fits in one row.
        let w = t.layout("送り先: デスクトップ", &TextStyle::new(16.0), 1.0).size.x;
        assert_eq!(t.layout("送り先: デスクトップ", &TextStyle::new(16.0).wrapped(w), 1.0).size.y, 20.0);
    }

    #[test]
    fn odd_text_is_fine() {
        let mut t = text();
        for s in ["", " ", "\n", "\r\n\t", "🎮👨‍👩‍👧", "\u{200b}", "שלום ABC", "e\u{301}", "\u{fffd}\u{e000}"] {
            for ppp in [1.0, 1.5, 2.0] {
                let r = t.layout(s, &TextStyle::new(13.0).clipped(40.0, 2), ppp);
                assert!(r.size.y > 0.0 && r.size.x.is_finite(), "{s:?}");
            }
        }
    }

    #[test]
    fn null_glyph_advances_read_as_zero() {
        unsafe {
            assert_eq!(glyph_advance(std::ptr::null(), 0), 0.0);
            assert_eq!(glyph_advance(std::ptr::null(), 3), 0.0);
            let vals = [4.5f32, 8.0];
            assert_eq!(glyph_advance(vals.as_ptr(), 0), 4.5);
            assert_eq!(glyph_advance(vals.as_ptr(), 1), 8.0);
        }
    }
}
