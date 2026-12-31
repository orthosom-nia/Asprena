//! Draws the screens without a GPU, for PNGs and tests, with the shader's sums.

use std::collections::HashMap;

use asprena_gui::{Atlas, PixelRect, Quads, Shader};

use super::{Background, CaptureImage, GuiFrame};

#[derive(Default)]
pub struct CpuGui {
    quads: Quads,
    images: HashMap<u64, (u32, u32, Vec<u8>)>,
}

impl CpuGui {
    pub fn set_image(&mut self, id: u64, width: u32, height: u32, rgba: &[u8]) -> anyhow::Result<()> {
        let needed = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4));
        anyhow::ensure!(width > 0 && height > 0 && needed == Some(rgba.len()), "wrong picture size");
        self.images.insert(id, (width, height, rgba.to_vec()));
        Ok(())
    }

    pub fn remove_image(&mut self, id: u64) {
        self.images.remove(&id);
    }

    /// Draws `part` of the frame into `pixels`, which hold the surface so far.
    pub fn draw(&mut self, frame: &GuiFrame, part: PixelRect, atlas: &Atlas, pixels: &mut [u8]) {
        let width = frame.size.0 as i32;
        let part = part.intersect(PixelRect::whole(frame.size));
        for y in part.top..part.bottom {
            for x in part.left..part.right {
                pixel(pixels, width, x, y).copy_from_slice(&frame.clear.0);
            }
        }
        if let Some(bg) = &frame.background {
            background(bg, frame.size, part, pixels);
        }
        self.quads.fill(frame.list, frame.pixels_per_point, frame.size, part);
        let shader = Shader { points: &self.quads.points, atlas };
        for b in &self.quads.batches {
            let image = b.image.and_then(|id| self.images.get(&id));
            let sample = |u: f32, v: f32| -> [f32; 4] {
                // One nobody registered shows nothing, as on the GPU.
                let Some((w, h, rgba)) = image else { return [0.0; 4] };
                let i = texel((*w, *h), u, v) * 4;
                std::array::from_fn(|c| f32::from(rgba[i + c]) / 255.0)
            };
            for q in &self.quads.quads[b.quads.start as usize..b.quads.end as usize] {
                let [left, top, right, bottom] = q.cover.map(i32::from);
                for y in top..bottom {
                    for x in left..right {
                        let c = shader.pixel(q, x, y, &sample);
                        let to = pixel(pixels, width, x, y);
                        for i in 0..4 {
                            to[i] = (c[i] * 255.0 + f32::from(to[i]) * (1.0 - c[3])).round() as u8;
                        }
                    }
                }
            }
        }
    }
}

fn pixel(pixels: &mut [u8], width: i32, x: i32, y: i32) -> &mut [u8] {
    let i = (y * width + x) as usize * 4;
    &mut pixels[i..i + 4]
}

fn texel((w, h): (u32, u32), u: f32, v: f32) -> usize {
    let at = |v: f32, n: u32| ((v * n as f32).max(0.0) as u32).min(n - 1) as usize;
    at(v, h) * w as usize + at(u, w)
}

/// Nearest pixel only: `sharpness` and `smooth` need the GPU.
fn background(bg: &Background, size: (u32, u32), part: PixelRect, pixels: &mut [u8]) {
    let CaptureImage::Cpu { width, height, pixels: source, bgra } = bg.image else {
        return;
    };
    let needed = (*width as usize).checked_mul(*height as usize).and_then(|n| n.checked_mul(4));
    if *width == 0 || *height == 0 || needed.is_none_or(|n| source.len() < n) {
        return;
    }
    let top = bg.top.clamp(0.0, 0.9 * size.1 as f32);
    let [u0, v0, u1, v1] = bg.crop;
    for y in part.top..part.bottom {
        let down = y as f32 + 0.5 - top;
        if down < 0.0 {
            continue;
        }
        for x in part.left..part.right {
            let u = u0 + (u1 - u0) * (x as f32 + 0.5) / size.0 as f32;
            let v = v0 + (v1 - v0) * down / (size.1 as f32 - top);
            let i = texel((*width, *height), u, v) * 4;
            let to = pixel(pixels, size.0 as i32, x, y);
            let order = if *bgra { [2, 1, 0] } else { [0, 1, 2] };
            for c in 0..3 {
                to[c] = (f32::from(source[i + order[c]]) * bg.brightness.max(0.1)).round() as u8;
            }
            to[3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use asprena_gui::text::FixedWidth;
    use asprena_gui::{damage, xy, Clipped, Color, Damage, DrawList, Xy, Rect, Corners, Shape, Stroke, Text, TextStyle};

    use super::*;

    const SIZE: (u32, u32) = (160, 120);

    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) as usize % n
        }
        fn in_range(&mut self, from: f32, to: f32) -> f32 {
            from + (to - from) * self.below(1000) as f32 / 1000.0
        }
        fn pos(&mut self) -> Xy {
            // Some partly or wholly outside.
            xy(self.in_range(-15.0, 110.0), self.in_range(-15.0, 90.0))
        }
        /// See-through, so the order shows.
        fn color(&mut self) -> Color {
            let mut byte = || self.below(256) as u8;
            Color::rgba(byte(), byte(), byte(), 40 + byte() / 2)
        }

        fn shape(&mut self, text: &mut Text, ppp: f32) -> Clipped {
            let (at, fill) = (self.pos(), self.color());
            let stroke = if self.below(2) == 0 { Stroke::NONE } else { Stroke::new(self.in_range(0.5, 4.0), self.color()) };
            let rect = Rect::new(at, xy(self.in_range(0.3, 40.0), self.in_range(0.3, 30.0)));
            let shape = match self.below(7) {
                0 | 1 => Shape::Rect { rect, rounding: Corners::all(self.in_range(0.0, 12.0)), fill, stroke, blur: 0.0 },
                2 => Shape::shadow(rect, Corners::all(4.0), xy(0.0, 3.0), self.in_range(2.0, 20.0), fill),
                3 => Shape::Circle { center: at, radius: self.in_range(0.5, 15.0), fill, stroke },
                4 => Shape::line((0..2 + self.below(4)).map(|_| self.pos()).collect::<Vec<_>>(), Stroke::new(self.in_range(0.5, 5.0), fill)),
                5 => Shape::Gradient { rect, rounding: Corners::all(self.in_range(0.0, 9.0)), colors: [0; 4].map(|_| self.color()) },
                _ => Shape::Text { pos: at, run: text.layout(["Ab", "hello", "x y z"][self.below(3)], &TextStyle::new(12.0), ppp), color: fill },
            };
            let clip = if self.below(4) == 0 { Rect::new(self.pos(), xy(50.0, 40.0)) } else { Rect::ALL };
            Clipped { clip, shape }
        }
    }

    #[test]
    fn drawing_the_damage_is_enough() {
        let mut r = Random(9);
        let (mut still, mut small, mut apart, mut frames) = (0, 0, 0, 0);
        for round in 0..60 {
            let ppp = [1.0, 1.5, 2.0][round % 3];
            let mut text = Text::new(Box::new(FixedWidth));
            let mut list = DrawList::default();
            list.items.extend((0..3 + r.below(25)).map(|_| r.shape(&mut text, ppp)));
            let (mut gui, mut damage) = (CpuGui::default(), Damage::default());
            let mut kept = vec![99; (SIZE.0 * SIZE.1 * 4) as usize];
            for step in 0..40 {
                // What a screen does between two frames.
                for _ in 0..r.below(3) {
                    let (n, i, j) = (list.items.len(), r.below(list.items.len().max(1)), r.below(list.items.len().max(1)));
                    match r.below(6) {
                        0 => list.items.insert(i, r.shape(&mut text, ppp)),
                        1 if n > 1 => drop(list.items.remove(i)),
                        2 if n > 1 => list.items.swap(i, j),
                        3 if n > 1 => {
                            let moved = list.items.remove(i);
                            list.items.insert(j.min(n - 1), moved);
                        }
                        4 if n > 0 => list.items[i].shape.map_colors(|c| c.times(0.7)),
                        _ if n > 0 => list.items[i] = r.shape(&mut text, ppp),
                        _ => {}
                    }
                }
                let clear = Color::rgb(20, 22, 30);
                let surface = damage::Surface { size: SIZE, pixels_per_point: ppp, clear, generation: text.generation() };
                let changed = damage.update(surface, &list);
                let frame = GuiFrame { size: SIZE, pixels_per_point: ppp, list: &list, changed: None, clear, background: None };
                changed.rects().iter().for_each(|part| gui.draw(&frame, *part, &text.atlas, &mut kept));
                let mut whole = vec![0; kept.len()];
                gui.draw(&frame, PixelRect::whole(SIZE), &text.atlas, &mut whole);
                let wrong = kept.chunks_exact(4).zip(whole.chunks_exact(4)).position(|(a, b)| a != b);
                assert_eq!(wrong.map(|i| (i as u32 % SIZE.0, i as u32 / SIZE.0)), None, "round {round} step {step}, drawn {changed:?}");
                frames += 1;
                still += i32::from(changed.is_empty());
                let area: i32 = changed.rects().iter().map(|r| (r.right - r.left) * (r.bottom - r.top)).sum();
                apart += i32::from(changed.rects().len() > 1);
                small += i32::from(!changed.is_empty() && area < (SIZE.0 * SIZE.1) as i32 / 2);
            }
        }
        assert!(still > frames / 5 && small > frames / 5 && apart > frames / 50, "{still}, {small} and {apart} of {frames}");
    }

    #[test]
    fn set_image_rejects_overflowing_size() {
        // (1<<31)^2 * 4 wraps to 0 (release), matching the empty slice.
        let mut gui = CpuGui::default();
        assert!(gui.set_image(1, 1 << 31, 1 << 31, &[]).is_err());
    }
}
