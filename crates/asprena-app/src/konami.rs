//! The hidden Konami code's effect: no words. For a few seconds every colour of Asprena's
//! own screens (grounds, text, borders, the accent and the rest of the theme) runs through
//! the rainbow, and both controllers tap a short rhythm. What a panel shows of a captured
//! window or desktop keeps its own colours.

use asprena_core::theme::{Accent, Theme};

/// How long the effect lasts, seconds.
pub const LENGTH: f32 = 4.0;

/// Seconds the theme takes to turn into the rainbow at the start, and back at the end.
const FADE_IN: f32 = 0.3;
const FADE_OUT: f32 = 0.6;

/// Haptic taps: (start second, length, strength). Three short, one long.
pub const TAPS: [(f32, f32, f32); 4] = [(0.0, 0.05, 0.6), (0.15, 0.05, 0.6), (0.3, 0.05, 0.6), (0.5, 0.25, 1.0)];

/// The hue `t` seconds in, 0..6 round the colour wheel (two turns in all).
fn hue(t: f32) -> f32 {
    (t / LENGTH * 2.0).fract() * 6.0
}

/// A colour of hue `h` (0..6), saturation `s` and lightness `l` (0..1).
fn hsl(h: f32, s: f32, l: f32) -> Accent {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let v = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Accent::new(v(r), v(g), v(b))
}

/// The colour of hue `h` whose brightness stands to the others' as `c`'s does: the
/// contrasts between the theme's colours shrink a little (their ratios to the power
/// 0.9), so that near-black grounds and near-white text have room to show the hue,
/// and text stays readable on its ground.
fn tinted(c: Accent, h: f32) -> Accent {
    // WCAG luminance + 0.05 runs 0.05..1.05; the tinted colours take 0.058..0.90.
    let (lo, hi) = ((0.05f32).ln(), (1.05f32).ln());
    let (to_lo, to_hi) = ((0.058f32).ln(), (0.90f32).ln());
    let k = ((c.luminance() + 0.05).ln() - lo) / (hi - lo);
    let want = (to_lo + k * (to_hi - to_lo)).exp() - 0.05;
    // The luminance grows with the lightness: halve the way there.
    let (mut a, mut b) = (0.0f32, 1.0f32);
    for _ in 0..20 {
        let m = (a + b) / 2.0;
        if hsl(h, 0.9, m).luminance() < want {
            a = m;
        } else {
            b = m;
        }
    }
    hsl(h, 0.9, (a + b) / 2.0)
}

/// `a` turned toward `b` by `k` (0..1).
fn mix(a: Accent, b: Accent, k: f32) -> Accent {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k).round() as u8;
    Accent::new(m(a.r, b.r), m(a.g, b.g), m(a.b, b.b))
}

/// The whole theme `t` seconds in, made from `base` (the theme as it is set); None once
/// the effect is over. Every colour takes the rainbow's hue and about its own brightness,
/// so text stays readable on its ground.
pub fn theme(t: f32, base: &Theme) -> Option<Theme> {
    if !(0.0..LENGTH).contains(&t) {
        return None;
    }
    let h = hue(t);
    let k = (t / FADE_IN).min((LENGTH - t) / FADE_OUT).clamp(0.0, 1.0);
    let tint = |c: Accent| mix(c, tinted(c, h), k);
    Some(Theme {
        dark: base.dark,
        accent: tint(base.accent),
        bg: tint(base.bg),
        bg_elevated: tint(base.bg_elevated),
        bg_sunken: tint(base.bg_sunken),
        glass: tint(base.glass),
        text: tint(base.text),
        text_dim: tint(base.text_dim),
        border: tint(base.border),
        danger: tint(base.danger),
        success: tint(base.success),
        warning: tint(base.warning),
    })
}

/// The taps that start in (from, to] seconds.
pub fn taps_between(from: f32, to: f32) -> impl Iterator<Item = (f32, f32)> {
    TAPS.into_iter().filter(move |t| (t.0 > from || (from < 0.0 && t.0 == 0.0)) && t.0 <= to).map(|t| (t.1, t.2))
}

/// The running effect.
pub struct Effect {
    start: std::time::Instant,
    last: f32,
}

impl Effect {
    pub fn start() -> Effect {
        Effect { start: std::time::Instant::now(), last: -1.0 }
    }

    /// One frame: the theme to show, made from `base` (None: over), and the taps to play now.
    pub fn frame(&mut self, base: &Theme) -> (Option<Theme>, Vec<(f32, f32)>) {
        let t = self.start.elapsed().as_secs_f32();
        // Past the end there are no taps: a stall must not play them all at once
        // on the frame that finds the effect already over.
        let taps = if t < LENGTH { taps_between(self.last, t).collect() } else { Vec::new() };
        self.last = t;
        (theme(t, base), taps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use asprena_core::theme::ThemeMode;

    /// WCAG contrast of two colours.
    fn contrast(a: Accent, b: Accent) -> f32 {
        let (x, y) = (a.luminance() + 0.05, b.luminance() + 0.05);
        x.max(y) / x.min(y)
    }

    #[test]
    fn colours_and_taps() {
        let base = Theme::from_mode(ThemeMode::Dark, Accent::default(), true);
        assert!(theme(-0.1, &base).is_none() && theme(LENGTH, &base).is_none());
        let mid = theme(LENGTH / 3.0 * 1.001, &base).unwrap().accent;
        assert!(mid.b > 200 && mid.r < mid.b && mid.g < mid.b, "two thirds of a turn in: blue, {mid:?}");
        // Every tap plays once across frames.
        let mut last = -1.0;
        let mut n = 0;
        for i in 0..100 {
            let t = i as f32 * 0.011;
            n += taps_between(last, t).count();
            last = t;
        }
        assert_eq!(n, TAPS.len());
    }

    #[test]
    fn a_frame_after_the_end_plays_no_taps() {
        // A stall past the end must not play every tap at once on the next frame.
        let base = Theme::from_mode(ThemeMode::Dark, Accent::default(), true);
        let mut e = Effect { start: std::time::Instant::now() - std::time::Duration::from_secs(10), last: -1.0 };
        let (theme, taps) = e.frame(&base);
        assert!(theme.is_none() && taps.is_empty());
    }

    #[test]
    fn whole_theme_runs_through_the_rainbow_and_stays_readable() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let base = Theme::from_mode(mode, Accent::default(), true);
            assert!(theme(LENGTH, &base).is_none());
            // At the very start nothing has changed yet.
            let first = theme(0.0, &base).unwrap();
            assert_eq!((first.bg, first.text, first.accent), (base.bg, base.text, base.accent));
            let mut bgs = Vec::new();
            for i in 1..40 {
                let t = FADE_IN + i as f32 * (LENGTH - FADE_IN - FADE_OUT) / 40.0;
                let th = theme(t, &base).unwrap();
                assert_eq!(th.dark, base.dark);
                for (fg, ground) in [(th.text, th.bg), (th.text, th.bg_elevated), (th.text, th.glass), (th.text_dim, th.bg)] {
                    assert!(contrast(fg, ground) > 4.5, "{mode:?} t={t}: {fg:?} on {ground:?}");
                }
                // The accent stands out from the ground about as well as it usually does
                // (to the power 0.9, less what rounding to 8 bits takes).
                assert!(contrast(th.accent, th.bg) > contrast(base.accent, base.bg).powf(0.88), "{mode:?} t={t}: {:?}", th.accent);
                // The grounds themselves are coloured, not grey.
                let b = th.bg;
                assert!(b.r.max(b.g).max(b.b) - b.r.min(b.g).min(b.b) > 20, "{mode:?} t={t}: {b:?}");
                bgs.push(b);
            }
            // And the colour moves.
            bgs.dedup();
            assert!(bgs.len() > 20);
        }
    }
}
