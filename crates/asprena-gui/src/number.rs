//! Numbers to drag, slide and type. All values are rounded to what a person would write: the
//! steps of a slider are 1, 2 or 5 of some power of ten, and at least a pixel.

use std::ops::RangeInclusive;

use crate::answer::{Answer, Edited, React};
use crate::draw::{Corners, Shape, Stroke};
use crate::field::{field, Field, Typing};
use crate::geom::{xy, Rect, Xy};
use crate::input::{Event, Key};
use crate::layout::Align;
use crate::part::{filled, Kind, Part};

const RAIL: f32 = 6.0;
/// Radius of the handle at rest, and held.
const HANDLE: f32 = 8.0;
const HELD: f32 = 10.0;

/// The kinds of numbers there are.
pub trait Value: Copy + PartialEq {
    /// The step if nothing else is said; 0: none.
    const STEP: f64 = 1.0;
    const ENDS: (f64, f64);
    fn get(self) -> f64;
    /// To the nearest there is.
    fn of(v: f64) -> Self;
}

impl Value for f32 {
    const STEP: f64 = 0.0;
    const ENDS: (f64, f64) = (f64::NEG_INFINITY, f64::INFINITY);
    fn get(self) -> f64 {
        self.into()
    }
    fn of(v: f64) -> Self {
        v as f32
    }
}
impl Value for f64 {
    const STEP: f64 = 0.0;
    const ENDS: (f64, f64) = (f64::NEG_INFINITY, f64::INFINITY);
    fn get(self) -> f64 {
        self
    }
    fn of(v: f64) -> Self {
        v
    }
}
impl Value for u8 {
    const ENDS: (f64, f64) = (0.0, 255.0);
    fn get(self) -> f64 {
        self.into()
    }
    fn of(v: f64) -> Self {
        v.round() as u8
    }
}
impl Value for i64 {
    // i64::MAX as f64 rounds up to 2^63, one past the largest i64;
    // `of` casts back with saturation, so the endpoint lands on
    // i64::MAX rather than wrapping.
    const ENDS: (f64, f64) = (i64::MIN as f64, i64::MAX as f64);
    fn get(self) -> f64 {
        self as f64
    }
    fn of(v: f64) -> Self {
        v.round() as i64
    }
}

/// Runs a control for the value as f64, and stores only what it changed.
fn edit<T: Value>(value: &mut T, control: impl FnOnce(f64) -> (f64, Answer)) -> Edited {
    let before = value.get();
    let (now, answer) = control(before);
    let old = *value;
    if now.to_bits() != before.to_bits() {
        *value = T::of(now);
    }
    // The bits too, so a NaN left alone is not a change every frame.
    Edited { changed: old != *value && before.to_bits() != value.get().to_bits(), answer }
}

// ---- Steps and texts

/// The least of 1, 2, 5, 10, 20 … (and 0.5, 0.2 …) that is not less than `v`.
pub fn round_step(v: f64) -> f64 {
    if v <= 0.0 || !v.is_finite() {
        return 1.0;
    }
    let least = v * (1.0 - 1e-9);
    let first = least.log10().floor() as i32 - 1;
    // Divided, a part of 1 is the nearest there is.
    let steps = (first..first + 4).flat_map(|n| [1.0, 2.0, 5.0].map(|m| if n < 0 { m / 10_f64.powi(-n) } else { m * 10_f64.powi(n) }));
    // Past the last finite power of ten the candidates overflow; the largest
    // finite number is the step then, never an endless one.
    steps.into_iter().find(|s| s.is_finite() && *s >= least).unwrap_or(f64::MAX)
}

/// Without the dust that sums of steps leave behind.
pub fn tidy(v: f64, step: f64) -> f64 {
    let digits = (4.0 - step.abs().log10().floor()).clamp(0.0, 15.0);
    let k = 10_f64.powi(digits as i32);
    let r = (v * k).round() / k;
    // Not -0 either.
    if r.is_finite() { r + 0.0 } else { v }
}

pub fn decimals(step: f64) -> usize {
    let fits = |n: &usize| {
        let v = step.abs() * 10_f64.powi(*n as i32);
        v.round() >= 1.0 && (v - v.round()).abs() < 1e-4
    };
    (0..6).find(fits).unwrap_or(6)
}

pub fn number_text(v: f64, decimals: usize) -> String {
    let mut s = format!("{v:.decimals$}");
    if s.starts_with('-') && !s.contains(|c: char| ('1'..='9').contains(&c)) && v.is_finite() {
        s.remove(0);
    }
    s
}

/// As people type it, also with a Japanese keyboard.
///
/// A comma is a decimal point (as in much of Europe), never a thousands
/// separator: "1,000" reads as 1.0. Deliberate -- guessing "comma plus
/// three digits means thousands" would misread a typed 1,000 meaning
/// one exactly, and the field shows the value back either way.
pub fn parse_number(text: &str) -> Option<f64> {
    let plain = text.chars().filter(|c| !c.is_whitespace()).map(|c| match c {
        '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
        ',' | '，' | '．' | '。' => '.',
        '－' | '−' | 'ー' => '-',
        '＋' => '+',
        c => c,
    });
    plain.collect::<String>().parse().ok().filter(|v: &f64| v.is_finite())
}

/// Goes from `a` to `b`; `step` 0: any place.
#[derive(Clone, Copy)]
struct Scale {
    a: f64,
    b: f64,
    step: f64,
}

impl Scale {
    /// From 0 to 1.
    fn share(&self, v: f64) -> f32 {
        if self.b <= self.a { 0.0 } else { ((v - self.a) / (self.b - self.a)).clamp(0.0, 1.0) as f32 }
    }
    /// The nearest place to `v` when they are `size` apart.
    fn nearest(&self, v: f64, size: f64) -> f64 {
        let Self { a, b, step } = *self;
        let (from, last) = if step > 0.0 { (a, a + ((b - a) / step + 1e-6).floor() * step) } else { (0.0, b) };
        let near = if v >= b { last } else { from + ((v - from) / size).round() * size };
        tidy(near.min(last).max(a), size)
    }
}

/// What a hand drags.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Grab {
    /// From the pointer to the middle of the handle.
    hold: f32,
    /// A number when that began, and how far the hand went.
    value: f64,
    way: f32,
}

// ---- Slider

/// Its range is enough: `slider(p, &mut v, 0.0..=1.0)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slider<'a> {
    pub from: f64,
    pub to: f64,
    /// 0: whole numbers go by 1, others by the pixel.
    pub step: f64,
    /// 0: the usual one.
    pub length: f32,
    /// Its value stands beside it and can be typed there.
    pub number: bool,
    pub suffix: &'a str,
}

impl<T: Value> From<RangeInclusive<T>> for Slider<'_> {
    fn from(r: RangeInclusive<T>) -> Self {
        Self { from: r.start().get(), to: r.end().get(), step: 0.0, length: 0.0, number: true, suffix: "" }
    }
}
impl Slider<'_> {
    pub fn of<T: Value>(range: RangeInclusive<T>) -> Self {
        range.into()
    }
}

/// A value that is not on a step or out of range stays as it is until the slider is used.
pub fn slider<'a, T: Value>(p: &mut Part, value: &mut T, how: impl Into<Slider<'a>>) -> Edited {
    let mut how = how.into();
    if !(how.step.is_finite() && how.step > 0.0) {
        how.step = T::STEP;
    }
    edit(value, |v| slide(p, v, &how))
}

fn slide(p: &mut Part, v: f64, how: &Slider) -> (f64, Answer) {
    let (scale, length) = (Scale { a: how.from.min(how.to), b: how.from.max(how.to), step: how.step }, if how.length > 0.0 { how.length } else { p.gaps.slider });
    if !how.number {
        return bar(p, v, scale, length);
    }
    let Scale { a, b, step } = scale;
    let both = p.block(Kind::Row, |p| {
        let (v, r) = bar(p, v, scale, length);
        let of_a_point = round_step((b - a) / f64::from((r.rect.width() - 2.0 * HELD).max(1.0)));
        let shown = v.max(a).min(b);
        let n = Number { from: a, to: b, step: if step > 0.0 { step } else { of_a_point }, prefix: "", suffix: how.suffix };
        let (typed, _) = dial(p, shown, &n);
        (if typed == shown { v } else { scale.nearest(typed, if step > 0.0 { step } else { 1e-6 }) }, r)
    });
    both.unwrap_or((v, Answer::default()))
}

fn bar(p: &mut Part, mut v: f64, scale: Scale, length: f32) -> (f64, Answer) {
    let r = p.widget(xy(length, p.gaps.least.y), React::Drag).1;
    let (way, from) = ((r.rect.width() - 2.0 * HELD).max(1.0), r.rect.left + HELD);
    if let Some((at, hand)) = r.at.zip(r.hand) {
        let is = scale.share(v) * way;
        let hold = &mut p.gui.kept.grabs[hand as usize].hold;
        if r.drag.began {
            let off = from + is - at.x;
            // Taken by its handle it does not jump.
            *hold = if off.abs() <= HELD { off } else { 0.0 };
        }
        let (hold, to) = (*hold, at.x + *hold - from);
        if !(r.drag.began && hold != 0.0) && (to - is).abs() > 0.01 {
            let pixel = (scale.b - scale.a) / f64::from(way) / f64::from(p.gui.pixels_per_point());
            let size = if scale.step > 0.0 { scale.step * round_step((pixel / scale.step).max(1.0)) } else { round_step(pixel) };
            v = scale.nearest(scale.a + f64::from((to / way).clamp(0.0, 1.0)) * (scale.b - scale.a), size);
        }
    }
    let (looks, x) = (p.gui.looks, from + scale.share(v) * way);
    let rail = Rect::centred(r.rect.middle(), xy(way + RAIL, RAIL));
    let round = Corners::all(0.5 * RAIL);
    p.paint(Shape::rect_filled(rail, round, looks.sunken));
    p.paint(Shape::rect_filled(Rect { right: x, ..rail }, round, looks.accent));
    let line = Stroke::new(1.0, if r.held { looks.accent } else { looks.of(&r).line.color });
    let radius = if r.held { HELD } else { HANDLE } - 1.0;
    p.paint(Shape::Circle { center: xy(x, rail.middle().y), radius, fill: looks.handle, stroke: line });
    (v, r)
}

// ---- Number

/// `number(p, &mut v, 0.0..=1.0)`, or with more: `Number { step: 0.1, ..Number::of(0.0..=1.0) }`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Number<'a> {
    pub from: f64,
    pub to: f64,
    /// 0: 1.
    pub step: f64,
    pub prefix: &'a str,
    pub suffix: &'a str,
}

impl<T: Value> From<RangeInclusive<T>> for Number<'_> {
    fn from(r: RangeInclusive<T>) -> Self {
        Self { from: r.start().get(), to: r.end().get(), step: 0.0, prefix: "", suffix: "" }
    }
}
impl Number<'_> {
    pub fn of<T: Value>(range: RangeInclusive<T>) -> Self {
        range.into()
    }
    /// All there are of a kind.
    pub fn any<T: Value>() -> Self {
        Self { from: T::ENDS.0, to: T::ENDS.1, step: 0.0, prefix: "", suffix: "" }
    }
    fn limit(&self, v: f64) -> f64 {
        v.max(self.from.min(self.to)).min(self.from.max(self.to))
    }
}

/// A number to drag, or to type after a click.
pub fn number<'a, T: Value>(p: &mut Part, value: &mut T, how: impl Into<Number<'a>>) -> Edited {
    let mut how = how.into();
    // Both ends inside what the type can hold, whichever way round they
    // were given (a reversed or out-of-range hand-built Number included).
    how.from = how.from.clamp(T::ENDS.0, T::ENDS.1);
    how.to = how.to.clamp(T::ENDS.0, T::ENDS.1);
    edit(value, |v| dial(p, v, &how))
}

fn dial(p: &mut Part, mut v: f64, how: &Number) -> (f64, Answer) {
    let id = p.next_name();
    let step = if how.step.is_finite() && how.step > 0.0 { how.step } else { 1.0 };
    let digits = decimals(step);
    let text = |v: f64| format!("{}{}{}", how.prefix, number_text(v, digits), how.suffix);
    // It keeps its size while it is dragged.
    let mut size = Xy::ZERO;
    let end = |v: f64| if v.abs() >= 1e9 { 0.0 } else { v };
    for v in [end(how.from), end(how.to), v] {
        let s = p.lay(&text(v), f32::INFINITY).size();
        size = xy(size.x.max(s.x), size.y.max(s.y));
    }
    let size = p.around(size);

    let mut answer = None;
    // Up/Down adjust the text as it stood at the frame's start, before
    // any Text typed in the same frame is spliced in by the field below:
    // a frame carrying both applies the step to the old digits, then the
    // typing lands. Accepted; the two rarely arrive together.
    if let Some(mut typed) = p.gui.take_typed(id) {
        if p.gui.has_focus(id) {
            let presses = |wanted: Key| p.gui.events().iter().filter(|e| matches!(e, Event::Key { key, pressed: true, .. } if *key == wanted)).count() as f64;
            let n = presses(Key::Up) - presses(Key::Down);
            if let Some(v) = parse_number(&typed).filter(|_| n != 0.0) {
                typed = number_text(how.limit(tidy(v + n * step, step)), digits);
            }
            answer = Some(field(p, &mut typed, Field { name: Some(id), size: Some(size), align: Align::Center, ..Field::USUAL }).answer);
        }
        if p.gui.lost_focus(id) {
            let as_shown = typed == number_text(v, digits);
            if let Some(new) = parse_number(&typed).filter(|_| !as_shown && !p.gui.key_pressed(Key::Escape)) {
                v = how.limit(new);
            }
        } else if p.gui.has_focus(id) {
            p.gui.keep_typed(id, typed);
        }
    }
    if let Some(r) = answer {
        return (v, r);
    }

    let (place, r) = p.widget(size, React::Both);
    if let Some(hand) = r.hand.filter(|_| r.drag.on || r.drag.began) {
        let g = &mut p.gui.kept.grabs[hand as usize];
        if r.drag.began {
            (g.value, g.way) = (v, 0.0);
        }
        g.way += r.drag.by.x;
        // Farther is faster.
        let n = (0.5 * f64::from(g.way) * (1.0 + 0.01 * f64::from(g.way.abs()))).round();
        v = if n == 0.0 { g.value } else { how.limit(tidy(g.value + n * step, step)) };
    }
    if r.clicked {
        let typed = number_text(v, digits);
        p.gui.kept.fields.insert(id, Typing::all_of(&typed));
        p.gui.keep_typed(id, typed);
        p.gui.focus(id);
    }
    let (looks, look) = (p.gui.looks, p.gui.looks.of(&r));
    p.paint(filled(place, looks.round(), look.fill, look.line));
    let laid = p.lay(&text(v), f32::INFINITY);
    p.paint(laid.inside(place, Align::Center));
    (v, r)
}
