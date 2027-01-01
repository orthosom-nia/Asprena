use serde::{Deserialize, Serialize};

/// A simple sRGB accent colour that can live in the platform-independent core.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct Accent {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// The crimson of the app icon.
impl Default for Accent {
    fn default() -> Self {
        Self {
            r: 255,
            g: 92,
            b: 116,
        }
    }
}

impl Accent {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn from_hex(s: &str) -> Option<Self> {
        let s = s.trim();
        let s = s.strip_prefix('#').unwrap_or(s);
        // Hex digits only: from_str_radix alone would also take a leading '+'.
        if !s.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let v = u32::from_str_radix(s, 16).ok()?;
        match s.len() {
            6 => Some(Self {
                r: (v >> 16) as u8,
                g: (v >> 8) as u8,
                b: v as u8,
            }),
            3 => Some(Self {
                r: (((v >> 8) & 0xf) * 17) as u8,
                g: (((v >> 4) & 0xf) * 17) as u8,
                b: ((v & 0xf) * 17) as u8,
            }),
            _ => None,
        }
    }

    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// Relative luminance (WCAG) for choosing readable text on the accent.
    pub fn luminance(self) -> f32 {
        fn lin(c: u8) -> f32 {
            let c = c as f32 / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * lin(self.r) + 0.7152 * lin(self.g) + 0.0722 * lin(self.b)
    }

    /// As it is, or darker (same hue), so that it can be read on a light ground.
    pub fn for_light(self) -> Self {
        const MOST: f32 = 0.26;
        let now = self.luminance();
        if now <= MOST {
            return self;
        }
        // Scaling the light scales the luminance; 2.4 is about the curve of sRGB.
        let k = (MOST / now).powf(1.0 / 2.4);
        let dark = |c: u8| ((c as f32 + 14.0) * k - 14.0).round().clamp(0.0, 255.0) as u8;
        Self::new(dark(self.r), dark(self.g), dark(self.b))
    }

    /// As it is, or lightened towards white (same hue direction), so
    /// that it can be read on a dark ground: the symmetric guarantee to
    /// [`Accent::for_light`]. A dynamic accent picked from a dark
    /// wallpaper would otherwise vanish into the dark theme.
    pub fn for_dark(self) -> Self {
        const LEAST: f32 = 0.12;
        if self.luminance() >= LEAST {
            return self;
        }
        // Mix towards white just enough (binary search on the mix).
        let mix = |t: f32| {
            let up = |c: u8| (c as f32 + (255.0 - c as f32) * t).round().clamp(0.0, 255.0) as u8;
            Self::new(up(self.r), up(self.g), up(self.b))
        };
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..24 {
            let mid = (lo + hi) / 2.0;
            if mix(mid).luminance() >= LEAST {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        mix(hi)
    }
}

impl From<String> for Accent {
    fn from(value: String) -> Self {
        Self::from_hex(&value).unwrap_or_else(|| {
            log::warn!("accent colour {value:?} is not #rgb/#rrggbb; using the default");
            Self::default()
        })
    }
}

impl From<Accent> for String {
    fn from(value: Accent) -> Self {
        value.to_hex()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
    /// Follow the Windows apps theme.
    System,
}

impl ThemeMode {
    pub fn resolve(self, system_dark: bool) -> Self {
        match self {
            ThemeMode::System => {
                if system_dark {
                    ThemeMode::Dark
                } else {
                    ThemeMode::Light
                }
            }
            other => other,
        }
    }
}

/// Concrete colour tokens consumed by the GUI. The greys have the violet tint of the app
/// icon's ground; success, warning and danger keep clear of its crimson.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub accent: Accent,
    pub bg: Accent,
    pub bg_elevated: Accent,
    pub bg_sunken: Accent,
    pub glass: Accent,
    pub text: Accent,
    pub text_dim: Accent,
    pub border: Accent,
    pub danger: Accent,
    pub success: Accent,
    pub warning: Accent,
}

impl Theme {
    pub fn from_mode(mode: ThemeMode, accent: Accent, system_dark: bool) -> Self {
        match mode.resolve(system_dark) {
            ThemeMode::Light => Self {
                dark: false,
                accent: accent.for_light(),
                bg: Accent::new(245, 243, 247),
                bg_elevated: Accent::new(253, 252, 255),
                bg_sunken: Accent::new(232, 228, 236),
                glass: Accent::new(250, 248, 252),
                text: Accent::new(27, 25, 31),
                text_dim: Accent::new(101, 95, 109),
                border: Accent::new(206, 201, 214),
                danger: Accent::new(200, 76, 28),
                success: Accent::new(43, 150, 103),
                warning: Accent::new(166, 138, 6),
            },
            _ => Self {
                dark: true,
                accent: accent.for_dark(),
                bg: Accent::new(15, 13, 18),
                bg_elevated: Accent::new(27, 24, 32),
                bg_sunken: Accent::new(10, 8, 12),
                glass: Accent::new(33, 28, 38),
                text: Accent::new(242, 240, 246),
                text_dim: Accent::new(166, 158, 176),
                border: Accent::new(68, 60, 79),
                danger: Accent::new(252, 118, 62),
                success: Accent::new(92, 216, 157),
                warning: Accent::new(244, 220, 75),
            },
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accents_can_be_read_on_light() {
        for hex in ["#ff5c74", "#ffba64", "#60b2ff", "#ffffff", "#ffff00", "#00ff00"] {
            let a = Accent::from_hex(hex).unwrap().for_light();
            assert!((0.2..0.27).contains(&a.luminance()), "{hex}: {} {}", a.to_hex(), a.luminance());
        }
        let deep = Accent::new(40, 60, 160);
        assert_eq!(deep.for_light(), deep);
        // One '#' at most, and hex digits only: no sign, no second '#'.
        assert_eq!(Accent::from_hex("+12345"), None);
        assert_eq!(Accent::from_hex("##fff"), None);
        assert_eq!(Accent::from_hex("#fff"), Some(Accent::new(255, 255, 255)));
        assert_eq!(Accent::from_hex("fff"), Some(Accent::new(255, 255, 255)));
        assert_eq!(Accent::from_hex("#ff5c74"), Some(Accent::default()));
        assert_eq!(Theme::from_mode(ThemeMode::Dark, Accent::default(), false).accent, Accent::default());
    }

    #[test]
    fn light_accents_keep_contrast_on_the_light_ground() {
        // for_light aims at a luminance of about 0.26 rather than capping it
        // exactly; what matters is that the result still stands out from the
        // light ground (WCAG non-text contrast of 3:1). The last colour is
        // the brightest result over the whole RGB cube, off the grid.
        let grid = (0..=255).step_by(17).flat_map(|r| {
            (0..=255).step_by(17).flat_map(move |g| (0..=255).step_by(17).map(move |b| (r, g, b)))
        });
        for (r, g, b) in grid.chain([(224, 237, 250)]) {
            let theme = Theme::from_mode(ThemeMode::Light, Accent::new(r, g, b), false);
            let contrast = (theme.bg.luminance() + 0.05) / (theme.accent.luminance() + 0.05);
            assert!(contrast >= 3.0, "{r},{g},{b}: {} contrast {contrast}", theme.accent.to_hex());
        }
    }

    #[test]
    fn accents_can_be_read_on_dark() {
        for hex in ["#000000", "#101018", "#1a1a6e", "#400000", "#003300"] {
            let a = Accent::from_hex(hex).unwrap().for_dark();
            assert!(a.luminance() >= 0.115, "{hex}: {} {}", a.to_hex(), a.luminance());
        }
        // Already bright enough: untouched, hue and all.
        assert_eq!(Accent::default().for_dark(), Accent::default());
        let navy = Accent::new(20, 20, 120).for_dark();
        assert!(navy.b > navy.r && navy.b > navy.g, "hue kept: {}", navy.to_hex());
        assert_eq!(
            Theme::from_mode(ThemeMode::Dark, Accent::new(0, 0, 0), false).accent.luminance() >= 0.115,
            true
        );
    }

    #[test]
    fn hex_parsing_round_trip_and_invalid_fallback() {
        // Distinct channels verify the 3-digit expansion (unlike #fff).
        assert_eq!(Accent::from_hex("#123"), Some(Accent::new(0x11, 0x22, 0x33)));
        assert_eq!(Accent::from_hex("#aBc"), Some(Accent::new(0xaa, 0xbb, 0xcc)));
        assert_eq!(Accent::from_hex("  #0aF0bC \t"), Some(Accent::new(0x0a, 0xf0, 0xbc)));

        let sample = Accent::new(0x0a, 0xf0, 0xbc);
        assert_eq!(Accent::from(String::from(sample)), sample);

        for bad in ["", "#", "12", "1234", "12345678", "-12345", "#gggggg", "# fff"] {
            assert_eq!(Accent::from_hex(bad), None, "unexpectedly parsed {bad:?}");
        }
        assert_eq!(Accent::from("not-a-color".to_string()), Accent::default());
    }

    #[test]
    fn luminance_matches_wcag_primaries_and_curve_threshold() {
        let approx = |a: f32, b: f32| (a - b).abs() < 1e-5;
        assert!(approx(Accent::new(0, 0, 0).luminance(), 0.0));
        assert!(approx(Accent::new(255, 255, 255).luminance(), 1.0));
        assert!(approx(Accent::new(255, 0, 0).luminance(), 0.2126));
        assert!(approx(Accent::new(0, 255, 0).luminance(), 0.7152));
        assert!(approx(Accent::new(0, 0, 255).luminance(), 0.0722));

        // 10/255 <= 0.03928 (linear branch) vs 11/255 > 0.03928 (gamma branch).
        let l10 = Accent::new(10, 10, 10).luminance();
        let l11 = Accent::new(11, 11, 11).luminance();
        assert!(approx(l10, (10.0_f32 / 255.0) / 12.92));
        assert!(approx(l11, ((11.0_f32 / 255.0 + 0.055) / 1.055).powf(2.4)));
        assert!(l10 < l11);
    }

    #[test]
    fn for_dark_boundary_and_idempotency() {
        let below = Accent::new(97, 97, 97);
        let at_or_above = Accent::new(98, 98, 98);
        assert_ne!(below.for_dark(), below);
        assert_eq!(at_or_above.for_dark(), at_or_above);

        let lifted_black = Accent::new(0, 0, 0).for_dark();
        assert_eq!((lifted_black.r, lifted_black.g), (lifted_black.b, lifted_black.b));

        for c in [
            Accent::new(0, 0, 0),
            Accent::new(80, 0, 0),
            Accent::new(0, 60, 0),
            Accent::new(20, 20, 120),
            below,
        ] {
            let lifted = c.for_dark();
            assert!(lifted.luminance() >= 0.12 - 1e-5, "{c:?} -> {lifted:?}");
            assert_eq!(lifted.for_dark(), lifted, "not idempotent for {c:?}");
        }
    }

    #[test]
    fn theme_mode_resolution_and_from_mode_polarity() {
        let resolve_cases = [
            (ThemeMode::Dark, false, ThemeMode::Dark),
            (ThemeMode::Dark, true, ThemeMode::Dark),
            (ThemeMode::Light, false, ThemeMode::Light),
            (ThemeMode::Light, true, ThemeMode::Light),
            (ThemeMode::System, false, ThemeMode::Light),
            (ThemeMode::System, true, ThemeMode::Dark),
        ];
        for (mode, system_dark, expected) in resolve_cases {
            assert_eq!(mode.resolve(system_dark), expected);
        }

        let white = Accent::new(255, 255, 255);
        let black = Accent::new(0, 0, 0);

        let sys_light = Theme::from_mode(ThemeMode::System, white, false);
        assert!(!sys_light.dark);
        assert_eq!(sys_light.accent, white.for_light());
        assert!(sys_light.bg.luminance() > sys_light.text.luminance() + 0.5);

        let sys_dark = Theme::from_mode(ThemeMode::System, black, true);
        assert!(sys_dark.dark);
        assert_eq!(sys_dark.accent, black.for_dark());
        assert!(sys_dark.text.luminance() > sys_dark.bg.luminance() + 0.5);

        assert!(!Theme::from_mode(ThemeMode::Light, white, true).dark);
        assert!(Theme::from_mode(ThemeMode::Dark, black, false).dark);
    }
}
