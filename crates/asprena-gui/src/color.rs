//! Colours as the renderer takes them: sRGB bytes with alpha already multiplied in.

/// Red, green, blue, alpha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color(pub [u8; 4]);

/// `v` · `a` / 255, to the nearest.
const fn share(v: u8, a: u8) -> u8 {
    ((v as u32 * a as u32 + 127) / 255) as u8
}

impl Color {
    pub const TRANSPARENT: Self = Self([0; 4]);
    pub const BLACK: Self = Self::black(255);
    pub const WHITE: Self = Self::white(255);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self([r, g, b, 255])
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self([share(r, a), share(g, a), share(b, a), a])
    }
    /// The bytes as they are. More than alpha shines.
    pub const fn premultiplied(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self([r, g, b, a])
    }
    pub const fn gray(v: u8) -> Self {
        Self::rgb(v, v, v)
    }
    /// See-through black.
    pub const fn black(a: u8) -> Self {
        Self([0, 0, 0, a])
    }
    pub const fn white(a: u8) -> Self {
        Self([a; 4])
    }
    /// So much of it is there, from 0 to 1.
    pub fn times(self, k: f32) -> Self {
        let k = (k.clamp(0.0, 1.0) * 255.0).round() as u8;
        Self(self.0.map(|v| share(v, k)))
    }
    /// Half way to `ground`: it cannot be used. Rounds down, unlike the others.
    pub fn switched_off(self, ground: Self) -> Self {
        let ([r, g, b, a], [x, y, z, _]) = (self.0, ground.0);
        let half = |v: u8, to: u8| ((u16::from(v) + u16::from(share(to, a))) / 2) as u8;
        Self([half(r, x), half(g, y), half(b, z), a])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_is_multiplied_in() {
        assert_eq!(Color::rgba(200, 100, 1, 128).0, [100, 50, 1, 128]);
        for v in 0..=255 {
            let c = Color::rgb(v, 255 - v, v / 2);
            let [r, g, b, _] = c.0;
            assert_eq!(Color::rgba(r, g, b, 255), c);
            assert_eq!(Color::rgba(r, g, b, 0), Color::TRANSPARENT);
            assert_eq!(Color::rgba(255, 255, 255, v), Color::white(v));
            assert!([Color::rgba(r, g, b, 90), Color::rgba(v, 255, 17, 90)].iter().all(|c| c.0.iter().all(|x| *x <= 90)));
            assert_eq!((c.times(1.0), c.times(0.0)), (c, Color::TRANSPARENT));
            for (half, whole) in c.times(0.5).0.into_iter().zip(c.0) {
                assert!((f32::from(half) - 0.5 * f32::from(whole)).abs() <= 1.0);
            }
        }
    }

    #[test]
    fn switched_off_is_half_way_to_the_ground() {
        let ground = Color::rgb(20, 40, 60);
        assert_eq!(Color::rgb(220, 240, 60).switched_off(ground), Color::rgb(120, 140, 60));
        assert_eq!(Color::TRANSPARENT.switched_off(ground), Color::TRANSPARENT);
        assert_eq!(ground.times(0.4).switched_off(ground), ground.times(0.4));
    }
}
