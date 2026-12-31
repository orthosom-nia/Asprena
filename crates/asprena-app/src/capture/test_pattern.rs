use std::sync::Arc;
use std::time::{Duration, Instant};

use super::CaptureFrame;

pub struct TestPattern {
    /// When the last picture was made; None before the first, which is due at once
    /// (an Instant a second ago need not exist just after the machine started).
    last: Option<Instant>,
    frame: Option<CaptureFrame>,
    tick: u32,
}

impl TestPattern {
    pub fn new() -> Self {
        Self {
            last: None,
            frame: None,
            tick: 0,
        }
    }

    pub fn poll(&mut self) -> Option<CaptureFrame> {
        if self.last.is_some_and(|t| t.elapsed() < Duration::from_millis(250)) {
            return self.frame.clone();
        }
        self.last = Some(Instant::now());
        self.tick = self.tick.wrapping_add(1);
        let (w, h) = (1920u32, 1080u32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        // Wallpaper gradient.
        for y in 0..h {
            for x in 0..w {
                let fx = x as f32 / w as f32;
                let fy = y as f32 / h as f32;
                let r = (18.0 + 26.0 * fx + 10.0 * fy) as u8;
                let g = (20.0 + 18.0 * fy + 8.0 * (1.0 - fx)) as u8;
                let b = (30.0 + 46.0 * (1.0 - fx) + 12.0 * fy) as u8;
                let i = ((y * w + x) * 4) as usize;
                px[i] = r;
                px[i + 1] = g;
                px[i + 2] = b;
                px[i + 3] = 255;
            }
        }
        // Faux desktop windows.
        let windows = [
            (
                120u32,
                110u32,
                760u32,
                470u32,
                [30u8, 34, 46],
                [96, 178, 255],
            ),
            (980u32, 260u32, 760u32, 500u32, [26, 30, 42], [78, 214, 156]),
            (
                300u32,
                640u32,
                620u32,
                300u32,
                [34, 28, 44],
                [255, 150, 110],
            ),
        ];
        for (wx, wy, ww, wh, bg, accent) in windows {
            fill_rect(&mut px, w, wx, wy, ww, wh, bg);
            fill_rect(
                &mut px,
                w,
                wx,
                wy,
                ww,
                32,
                [accent[0] / 3 + 20, accent[1] / 3 + 20, accent[2] / 3 + 22],
            );
            fill_rect(&mut px, w, wx + 10, wy + 10, 10, 10, accent);
            for i in 0..3 {
                fill_rect(
                    &mut px,
                    w,
                    wx + ww - 24 - i * 18,
                    wy + 11,
                    8,
                    8,
                    [180, 186, 200],
                );
            }
            // Content lines.
            for i in 0..8 {
                let lw = (ww as f32 * (0.35 + ((i * 37) % 45) as f32 / 100.0)) as u32;
                fill_rect(&mut px, w, wx + 28, wy + 64 + i * 34, lw, 8, [70, 78, 96]);
            }
            fill_rect(&mut px, w, wx + 28, wy + wh - 54, 140, 30, accent);
        }
        // Taskbar.
        fill_rect(&mut px, w, 0, 1010, w, 70, [12, 14, 20]);
        for i in 0..6 {
            fill_rect(
                &mut px,
                w,
                40 + i * 58,
                1028,
                34,
                34,
                [70 + i as u8 * 18, 90, 150],
            );
        }
        // Clock (seven segment-ish blocks).
        let secs = self.tick as u64;
        let mins = secs / 60;
        let digits = [(mins / 10) % 6 + 3, mins % 10];
        let mut dx = 1740;
        for d in digits {
            draw_digit(&mut px, w, dx, 1022, 26, 44, d as u8, [230, 235, 245]);
            dx += 36;
        }
        fill_rect(&mut px, w, 1740, 1020, 74, 2, [90, 100, 120]);
        let frame = CaptureFrame::Cpu {
            width: w,
            height: h,
            pixels: Arc::new(px),
            bgra: false,
        };
        self.frame = Some(frame.clone());
        Some(frame)
    }
}

fn fill_rect(px: &mut [u8], w: u32, x: u32, y: u32, rw: u32, rh: u32, c: [u8; 3]) {
    for yy in y..(y + rh).min(1080) {
        for xx in x..(x + rw).min(w) {
            let i = ((yy * w + xx) * 4) as usize;
            px[i] = c[0];
            px[i + 1] = c[1];
            px[i + 2] = c[2];
            px[i + 3] = 255;
        }
    }
}

fn draw_digit(px: &mut [u8], w: u32, x: u32, y: u32, dw: u32, dh: u32, d: u8, c: [u8; 3]) {
    // 0..9 segments (a,b,c,d,e,f,g)
    const SEG: [u8; 10] = [
        0b0111111, 0b0000110, 0b1011011, 0b1001111, 0b1100110, 0b1101101, 0b1111101, 0b0000111,
        0b1111111, 0b1101111,
    ];
    let s = SEG[(d % 10) as usize];
    let t = 4;
    let segs = [
        (x, y, dw, t),
        (x + dw - t, y, t, dh / 2),
        (x + dw - t, y + dh / 2, t, dh / 2),
        (x, y + dh - t, dw, t),
        (x, y + dh / 2, t, dh / 2),
        (x, y, t, dh / 2),
        (x, y + dh / 2 - t / 2, dw, t),
    ];
    for (i, (sx, sy, sw, sh)) in segs.iter().enumerate() {
        if s & (1 << i) != 0 {
            fill_rect(px, w, *sx, *sy, *sw, *sh, c);
        }
    }
}
