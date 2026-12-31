//! Texts, buttons, folds, lists to choose from, tables. All are made of what `Part` offers to
//! everybody: take a place, react, paint.

use std::hash::Hash;
use std::sync::Arc;

use crate::answer::{Answer, Edited, React};
use crate::color::Color;
use crate::draw::{Corners, GlyphRun, Shape, Stroke};
use crate::geom::{xy, Rect, Xy};
use crate::layout::{align_in, Align, Fill};
use crate::part::{filled, Part};
use crate::scroll::Scroll;
use crate::text::{Family, TextStyle};

/// Between a sign and its text.
const BESIDE: f32 = 8.0;
/// Of an opened list: its greatest height, and between its entries.
const LIST_HEIGHT: f32 = 260.0;
const LIST_GAP: f32 = 2.0;

// ---- Looks

/// How a control looks in one state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub fill: Color,
    pub line: Stroke,
    /// Arrows and other signs.
    pub sign: Color,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Looks {
    pub idle: Look,
    pub pointed: Look,
    pub pressed: Look,
    /// Its list is open.
    pub open: Look,
    pub rounding: f32,
    /// What is typed into, empty boxes, rails.
    pub sunken: Color,
    pub accent: Color,
    pub on_accent: Color,
    /// Behind what is chosen, and selected text.
    pub chosen: Color,
    /// Of a slider.
    pub handle: Color,
    /// Between things.
    pub line: Stroke,
    /// Of strong words.
    pub bright: Color,
}

impl Default for Looks {
    fn default() -> Self {
        let look = |fill, line, sign| Look { fill: Color::gray(fill), line: Stroke::new(1.0, Color::gray(line)), sign: Color::gray(sign) };
        Self {
            idle: look(52, 78, 190),
            pointed: look(66, 150, 240),
            pressed: look(84, 220, 255),
            open: look(40, 150, 220),
            rounding: 7.0,
            sunken: Color::gray(14),
            accent: Color::rgb(90, 160, 240),
            on_accent: Color::BLACK,
            chosen: Color::rgb(40, 74, 112),
            handle: Color::gray(240),
            line: Stroke::new(1.0, Color::gray(64)),
            bright: Color::WHITE,
        }
    }
}

impl Looks {
    pub fn of(&self, r: &Answer) -> Look {
        match () {
            _ if r.held || r.clicked => self.pressed,
            _ if r.pointed => self.pointed,
            _ => self.idle,
        }
    }
    pub(crate) fn of_owner(&self, r: &Answer, open: bool) -> Look {
        if open { self.open } else { self.of(r) }
    }
    pub(crate) fn round(&self) -> Corners {
        Corners::all(self.rounding)
    }
}

// ---- Texts

/// How words are written.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Style {
    /// 0: the usual one.
    pub size: f32,
    /// None: the usual one, or the bright one.
    pub color: Option<Color>,
    /// In the bright colour, not thicker.
    pub strong: bool,
    pub mono: bool,
}

impl Style {
    pub const USUAL: Self = Self { size: 0.0, color: None, strong: false, mono: false };
    pub const STRONG: Self = Self { strong: true, ..Self::USUAL };
    pub const MONO: Self = Self { mono: true, ..Self::USUAL };

    pub const fn size(size: f32) -> Self {
        Self { size, ..Self::USUAL }
    }
    pub const fn color(self, color: Color) -> Self {
        Self { color: Some(color), ..self }
    }
    pub const fn strong(self) -> Self {
        Self { strong: true, ..self }
    }
    pub const fn mono(self) -> Self {
        Self { mono: true, ..self }
    }
    pub const fn of(self, text: &str) -> Words<'_> {
        Words { text, style: self }
    }
}

/// A text and how it is written. A plain `&str` will do where one is asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Words<'a> {
    pub text: &'a str,
    pub style: Style,
}

impl<'a> From<&'a str> for Words<'a> {
    fn from(text: &'a str) -> Self {
        Style::USUAL.of(text)
    }
}
impl<'a> From<&'a String> for Words<'a> {
    fn from(text: &'a String) -> Self {
        Style::USUAL.of(text)
    }
}

/// Words that know their size.
#[derive(Clone, Debug)]
pub struct Laid {
    pub run: Arc<GlyphRun>,
    pub color: Color,
}

impl Laid {
    pub fn size(&self) -> Xy {
        self.run.size
    }
    /// `pos`: its left top.
    pub fn at(self, pos: Xy) -> Shape {
        Shape::Text { pos, run: self.run, color: self.color }
    }
    pub fn inside(self, place: Rect, across: Align) -> Shape {
        let pos = align_in(self.size(), place, across, Align::Center).left_top();
        self.at(pos)
    }
}

impl Part<'_> {
    pub(crate) fn text_style(&self, s: Style) -> TextStyle {
        let family = if s.mono { Family::Monospace } else { Family::Proportional };
        let usual = if s.mono { self.gui.mono_size } else { self.gui.text_size };
        TextStyle { family, ..TextStyle::new(if s.size > 0.0 { s.size } else { usual }) }
    }
    fn lay_as(&mut self, w: Words, style: &TextStyle) -> Laid {
        let usual = if w.style.strong { self.gui.looks.bright } else { self.gui.text_color };
        Laid { run: self.gui.layout_text(w.text, style), color: w.style.color.unwrap_or(usual) }
    }
    /// Lays words out in rows of `width`, which may be infinite. Paint them with `Laid::at`.
    pub fn lay<'a>(&mut self, words: impl Into<Words<'a>>, width: f32) -> Laid {
        let w = words.into();
        self.lay_as(w, &self.text_style(w.style).wrapped(width))
    }
    /// In one row of at most `width`, with "…" where it is cut.
    pub fn lay_cut<'a>(&mut self, words: impl Into<Words<'a>>, width: f32) -> Laid {
        let w = words.into();
        self.lay_as(w, &self.text_style(w.style).clipped(width, 1))
    }
    /// Paints words with this point at their left, middle or right, top, middle or bottom.
    /// Returns where they are. They take no space.
    pub fn text_at<'a>(&mut self, point: Xy, (across, down): (Align, Align), words: impl Into<Words<'a>>) -> Rect {
        let laid = self.lay(words, f32::INFINITY);
        let rect = align_in(laid.size(), Rect::corners(point, point), across, down);
        self.paint(laid.at(rect.left_top()));
        rect
    }
}

/// A text; it wraps.
pub fn label<'a>(p: &mut Part, words: impl Into<Words<'a>>) -> Answer {
    label_as(p, React::Point, words)
}

/// A text that reacts.
pub fn label_as<'a>(p: &mut Part, how: React, words: impl Into<Words<'a>>) -> Answer {
    let laid = p.lay(words, p.text_width());
    place_words(p, how, laid)
}

/// One row, cut to the space there is. The rest is in its tooltip.
pub fn cut_label<'a>(p: &mut Part, words: impl Into<Words<'a>>) -> Answer {
    let words = words.into();
    let laid = p.lay_cut(words, p.width());
    let cut = laid.run.cut;
    let r = place_words(p, React::Point, laid);
    if cut && p.sees(r.rect) { r.tip(p, words.text) } else { r }
}

fn place_words(p: &mut Part, how: React, laid: Laid) -> Answer {
    let (at, r) = p.widget(laid.size(), how);
    p.paint(laid.at(at.left_top()));
    r
}

impl Answer {
    /// Shows this once the pointer rests on it.
    pub fn tip<'a>(self, p: &mut Part, words: impl Into<Words<'a>>) -> Self {
        p.tooltip(&self, |p| {
            label(p, words);
        });
        self
    }
}

// ---- Buttons

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PushButton<'a> {
    pub words: Words<'a>,
    pub least: Xy,
    /// These three stay the same in every state, if given.
    pub fill: Option<Color>,
    pub line: Option<Stroke>,
    pub rounding: Option<f32>,
    /// Hardly higher than its text.
    pub low: bool,
    /// It can be dragged as well.
    pub drags: bool,
}

impl<'a> PushButton<'a> {
    pub fn of(words: impl Into<Words<'a>>) -> Self {
        Self { words: words.into(), ..Self::default() }
    }
}
impl<'a> From<&'a str> for PushButton<'a> {
    fn from(text: &'a str) -> Self {
        Self::of(text)
    }
}
impl<'a> From<&'a String> for PushButton<'a> {
    fn from(text: &'a String) -> Self {
        Self::of(text)
    }
}
impl<'a> From<Words<'a>> for PushButton<'a> {
    fn from(words: Words<'a>) -> Self {
        Self::of(words)
    }
}

pub fn button<'a>(p: &mut Part, what: impl Into<PushButton<'a>>) -> Answer {
    let b = what.into();
    let laid = p.lay(b.words, f32::INFINITY);
    let mut size = p.around(laid.size());
    if b.low {
        size.y = laid.size().y + 2.0;
    }
    let size = xy(size.x.max(b.least.x), size.y.max(b.least.y));
    let r = p.widget(size, if b.drags { React::Both } else { React::Click }).1;
    let (look, usual) = (p.gui.looks.of(&r), p.gui.looks.rounding);
    let round = Corners::all(b.rounding.unwrap_or(usual));
    p.paint(filled(r.rect, round, b.fill.unwrap_or(look.fill), b.line.unwrap_or(look.line)));
    p.paint(laid.inside(r.rect, Align::Center));
    r
}

/// One of several to choose from.
pub fn choice<'a>(p: &mut Part, chosen: bool, words: impl Into<Words<'a>>) -> Answer {
    let laid = p.lay(words, f32::INFINITY);
    let r = p.widget(p.around(laid.size()), React::Click).1;
    let (looks, pointed) = (p.gui.looks, r.pointed);
    if chosen || pointed {
        let look = looks.of(&r);
        p.paint(filled(r.rect, looks.round(), if chosen { looks.chosen } else { look.fill }, if pointed { look.line } else { Stroke::NONE }));
    }
    let padding = p.gaps.padding.x;
    p.paint(laid.inside(r.rect.inset_xy(xy(padding, 0.0)), Align::Min));
    r
}

/// A box that is on or off, and its text (may be empty).
pub fn check<'a>(p: &mut Part, on: &mut bool, words: impl Into<Words<'a>>) -> Edited {
    let (words, side, least) = (words.into(), p.gaps.icon, p.gaps.least.y);
    let beside = side + BESIDE;
    let laid = (!words.text.is_empty()).then(|| p.lay(words, p.text_width() - beside));
    let text = laid.as_ref().map_or(Xy::ZERO, |l| l.size() + xy(beside, 0.0));
    let r = p.widget(xy(text.x.max(least), text.y.max(least)), React::Click).1;
    *on ^= r.clicked;

    let (looks, left) = (p.gui.looks, r.rect.left_middle());
    let middle = left + xy(0.5 * side, 0.0);
    let fill = if *on { looks.accent } else { looks.sunken };
    p.paint(filled(Rect::centred(middle, Xy::both(side)), Corners::all(0.25 * side), fill, looks.of(&r).line));
    if *on {
        let tick = [xy(-0.24, 0.02), xy(-0.07, 0.19), xy(0.25, -0.17)].map(|v| middle + v * side);
        p.paint(Shape::line(tick, Stroke::new(0.12 * side, looks.on_accent)));
    }
    if let Some(laid) = laid {
        p.paint(laid.inside(Rect { left: left.x + beside, ..r.rect }, Align::Min));
    }
    Edited { changed: r.clicked, answer: r }
}

/// A line across all the space there is.
pub fn separator(p: &mut Part) {
    let width = if p.is_measuring() { 0.0 } else { p.width() };
    let at = p.take(xy(width, 1.0));
    let (y, line) = (p.gui.pixel_center(at.middle().y), p.gui.looks.line);
    p.paint(Shape::segment(xy(at.left, y), xy(at.right, y), line));
}

/// The sign of a list or a fold: down, turned clockwise by `turn` of the whole way round.
/// `side`: the space it has.
pub(crate) fn arrow(middle: Xy, side: f32, turn: f32, color: Color) -> Shape {
    let s = 0.25 * side;
    let points = [xy(-s, -0.5 * s), xy(0.0, 0.5 * s), xy(s, -0.5 * s)].map(|v| middle + v.turned(turn));
    Shape::line(points, Stroke::new(0.4 * s, color))
}

// ---- What opens

/// Kept of a fold.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Fold {
    open: bool,
    /// Of its contents, once they were built.
    height: Option<f32>,
}

/// A title that shows and hides what `add` makes. Its title is its name in this part, which is
/// one filled downwards. None while it is closed.
pub fn fold<R>(p: &mut Part, title: &str, add: impl FnOnce(&mut Part) -> R) -> Option<R> {
    fold_as(p, title, title, add)
}

/// The same with another name than its title, for a title that changes.
pub fn fold_as<R>(p: &mut Part, name: &str, title: &str, add: impl FnOnce(&mut Part) -> R) -> Option<R> {
    let (id, inside) = (p.name(name), p.count_name());
    let (icon, pad) = (p.gaps.icon, p.gaps.padding.x);
    let beside = icon + BESIDE;
    let laid = p.lay(title, f32::INFINITY);
    let place = p.take(p.around(xy(beside + laid.size().x, laid.size().y)));
    let r = p.react_as(id, place, React::Click);
    let mut f = p.gui.kept.folds.get(&id).copied().unwrap_or_default();
    if r.clicked {
        f.open = !f.open;
        p.gui.request_repaint();
    }
    let seconds = p.gui.animation_time;
    let shown = p.gui.animate_soft(id, f.open, seconds);

    let (looks, left) = (p.gui.looks, place.left_middle() + xy(pad, 0.0));
    if r.pointed {
        p.paint(filled(place, looks.round(), looks.pointed.fill, Stroke::NONE));
    }
    p.paint(arrow(left + xy(0.5 * icon, 0.0), icon, 0.25 * (shown - 1.0), looks.of(&r).sign));
    p.paint(laid.inside(Rect { left: left.x + beside, ..place }, Align::Min));

    let mut out = None;
    if shown > 0.0 {
        let room = p.room();
        let most = if shown < 1.0 { shown * f.height.unwrap_or(0.0) } else { f32::INFINITY };
        if f.height.is_none() && !p.is_measuring() {
            p.gui.request_rebuild();
        }
        let mut inner = p.inner(inside, Fill::Down, Rect { left: room.left + beside, ..room }, 0.0, 0.0);
        inner.root_names(id);
        inner.clip_to(Rect { bottom: room.top + most, ..Rect::ALL });
        out = Some(add(&mut inner));
        let used = inner.used();
        f.height = Some(used.height());
        p.occupy(Rect::corners(room.left_top(), xy(used.right, room.top + used.height().min(most))));
    }
    p.gui.kept.folds.insert(id, f);
    out
}

/// A button `width` wide that shows `text` and opens a list of what `add` makes. A click on
/// something in the list closes it. The answer is the button's; the list is
/// `answer.id.with("list")` for `Gui::toggle_popup`.
pub fn list<R>(p: &mut Part, name: impl Hash, text: &str, width: f32, add: impl FnOnce(&mut Part) -> R) -> (Option<R>, Answer) {
    let (id, icon, pad) = (p.name(name), p.gaps.icon, p.gaps.padding.x);
    let laid = p.lay_cut(text, (width - 3.0 * pad - icon).max(20.0));
    let place = p.take(xy(width, p.around(laid.size()).y));
    let (r, opened) = (p.react_as(id, place, React::Click), id.with("list"));
    if r.clicked {
        p.gui.toggle_popup(opened);
    }
    let open = p.gui.is_popup_open(opened);
    let (looks, look) = (p.gui.looks, p.gui.looks.of_owner(&r, open));
    p.paint(filled(place, looks.round(), look.fill, look.line));
    p.paint(arrow(place.right_middle() - xy(pad + 0.5 * icon, 0.0), icon, if open { 0.5 } else { 0.0 }, look.sign));
    p.paint(laid.inside(place.inset_xy(xy(pad, 0.0)), Align::Min));
    let chosen = p.popup(opened, &r, false, |p| {
        p.one_row = true;
        p.scroll(Scroll::vertical().max(LIST_HEIGHT), "entries", |p| {
            p.gaps.gap.y = LIST_GAP;
            add(p)
        })
    });
    (chosen, r)
}

// ---- Tables

/// Rows of texts. Each column is as wide as its widest text; the last one wraps. `gap`: between
/// columns, and below each row.
pub fn table<const N: usize>(p: &mut Part, gap: Xy, striped: bool, rows: &[[Words; N]]) -> Answer {
    let mut runs: Vec<Option<Laid>> = Vec::with_capacity(rows.len() * N);
    runs.resize(rows.len() * N, None);
    let (mut lefts, mut width) = ([0.0; N], 0.0);
    for c in 0..N {
        lefts[c] = width;
        let most = if c + 1 == N { (p.width() - width).max(60.0) } else { f32::INFINITY };
        let mut widest = 0.0_f32;
        for (r, row) in rows.iter().enumerate() {
            let laid = p.lay(row[c], most);
            widest = widest.max(laid.size().x);
            runs[r * N + c] = Some(laid);
        }
        width += widest + if c + 1 < N { gap.x } else { 0.0 };
    }
    let height = |r: usize| runs[r * N..][..N].iter().flatten().fold(0.0_f32, |h, l| h.max(l.size().y)) + gap.y;
    let heights: Vec<f32> = (0..rows.len()).map(height).collect();
    let (at, answer) = p.widget(xy(width, heights.iter().sum()), React::Point);
    let mut row = Rect { bottom: at.top, ..at };
    for (r, height) in heights.into_iter().enumerate() {
        row = Rect { top: row.bottom, bottom: row.bottom + height, ..row };
        if !p.sees(row) {
            continue;
        }
        if striped && r % 2 == 1 {
            let stripe = p.gui.stripe;
            p.paint(Shape::rect_filled(row.grow_xy(xy(4.0, 0.0)), Corners::all(2.0), stripe));
        }
        for (laid, left) in runs[r * N..][..N].iter_mut().zip(lefts) {
            if let Some(laid) = laid.take() {
                p.paint(laid.inside(Rect { left: at.left + left, ..row }, Align::Min));
            }
        }
    }
    answer
}
