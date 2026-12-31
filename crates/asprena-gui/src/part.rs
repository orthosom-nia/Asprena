//! Where things go. A part is a piece of the surface that is filled with one thing after
//! another; blocks (rows, stacks, boxes) are parts that take the space of their contents.
//!
//! The size of a block is known only when it was built, but its contents are placed by it: a
//! row has one middle line, and a block at the right end starts at its left. So each block is
//! built for the size it had in the last frame, and the frame once more if that was wrong.
//! Blocks far out of sight are not built at all while nothing can have changed in them.

use std::hash::Hash;

use crate::answer::{Answer, React};
use crate::color::Color;
use crate::draw::{Corners, Shape, Stroke};
use crate::geom::{xy, Rect, Xy};
use crate::gui::{Gui, Id, Layer};
use crate::layout::{Fill, Pen, SAME};

/// So near to what can be seen a block is built: its shadow may show, or it is to be scrolled to.
const NEARNESS: f32 = 32.0;

/// Distances and sizes of a part, and of the parts made in it afterwards.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gaps {
    /// Between things.
    pub gap: Xy,
    /// The least size of something to press. A row is at least as high.
    pub least: Xy,
    /// Around the text of a button.
    pub padding: Xy,
    /// Side of a check box; space for the arrow of a list.
    pub icon: f32,
    /// Length of a slider.
    pub slider: f32,
}

impl Gaps {
    pub const USUAL: Self = Self { gap: xy(8.0, 8.0), least: xy(36.0, 30.0), padding: xy(10.0, 5.0), icon: 20.0, slider: 180.0 };

    pub fn scaled(self, k: f32) -> Self {
        Self { gap: self.gap * k, least: self.least * k, padding: self.padding * k, icon: self.icon * k, slider: self.slider * k }
    }
}
impl Default for Gaps {
    fn default() -> Self {
        Self::USUAL
    }
}

/// Space inside a box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Padding {
    pub left_top: Xy,
    pub right_bottom: Xy,
}

impl Padding {
    pub const fn all(v: f32) -> Self {
        Self::each(v, v)
    }
    /// At both sides, above and below.
    pub const fn each(across: f32, down: f32) -> Self {
        Self { left_top: xy(across, down), right_bottom: xy(across, down) }
    }
    fn size(&self) -> Xy {
        self.left_top + self.right_bottom
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shadow {
    pub offset: Xy,
    pub blur: f32,
    pub color: Color,
}

/// How a box looks. The default is nothing at all.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub padding: Padding,
    pub rounding: f32,
    pub fill: Color,
    pub line: Option<Stroke>,
    pub shadow: Option<Shadow>,
}

impl Frame {
    fn shapes(&self, at: Rect) -> [Option<Shape>; 2] {
        let round = Corners::all(self.rounding);
        let line = self.line.unwrap_or(Stroke::NONE);
        let seen = self.fill != Color::TRANSPARENT || !line.is_empty();
        [
            self.shadow.filter(|s| s.color != Color::TRANSPARENT).map(|s| Shape::shadow(at, round, s.offset, s.blur, s.color)),
            seen.then(|| filled(at, round, self.fill, line)),
        ]
    }
}

/// A box in one shape.
pub(crate) fn filled(rect: Rect, rounding: Corners, fill: Color, stroke: Stroke) -> Shape {
    Shape::Rect { rect, rounding, fill, stroke, blur: 0.0 }
}

/// A block as it came out last.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Block {
    size: Xy,
    /// The width it could have had.
    offered: f32,
    pub(crate) round: u32,
    /// Something in it is held, typed into, or waits for its tooltip.
    busy: bool,
    /// When something in it has to be built again.
    wakes: f64,
}

#[derive(Clone, Copy)]
pub(crate) enum Kind<'a> {
    Row,
    Lines,
    Stack,
    Indented(f32),
    /// `true`: as wide as possible.
    Box(&'a Frame, bool),
}

impl Kind<'_> {
    fn padding(self) -> Padding {
        match self {
            Self::Box(frame, _) => frame.padding,
            Self::Indented(by) => Padding { left_top: xy(by, 0.0), right_bottom: Xy::ZERO },
            _ => Padding::default(),
        }
    }
}

/// A block while its contents are built.
struct Open<'a> {
    kind: Kind<'a>,
    name: Id,
    /// What it was built for.
    guess: Xy,
    offered: f32,
    inside: Rect,
    /// What there was before it.
    widgets: usize,
    tooltips: usize,
    shapes: usize,
    repaint_after: Option<f64>,
}

pub struct Part<'g> {
    /// The surface: time, keys, what is remembered.
    pub gui: &'g mut Gui,
    /// May be changed for what follows in this part.
    pub gaps: Gaps,
    pen: Pen,
    /// While it is filled from its other end: what is left for this one, and its distances.
    rest: Option<(Pen, Gaps)>,
    name: Id,
    /// Unnamed things so far, from this end and from the other.
    counts: [u32; 2],
    /// Names that do not depend on counting hang on these.
    root: Id,
    depth: u32,
    layer: Layer,
    clip: Rect,
    opacity: f32,
    on: bool,
    measuring: bool,
    /// Texts do not wrap.
    pub(crate) one_row: bool,
    last: Rect,
}

impl Gui {
    /// Starts to fill `rect`, from its top downwards. `let p = &mut gui.part(..)`.
    pub fn part(&mut self, name: impl Hash, layer: Layer, rect: Rect) -> Part<'_> {
        self.part_named(Id::new(name), layer, rect, rect)
    }
    pub(crate) fn part_named(&mut self, name: Id, layer: Layer, rect: Rect, clip: Rect) -> Part<'_> {
        let gaps = self.spacing;
        let pen = Pen::new(Fill::Down, rect, 0.0, 0.0);
        Part { gui: self, gaps, pen, rest: None, name, counts: [0; 2], root: name, depth: 0, layer, clip, opacity: 1.0, on: true, measuring: false, one_row: false, last: rect }
    }
}

/// Parts in it. A closure is not run while its block is out of sight; its value is then the default.
impl Part<'_> {
    /// Things side by side with one middle line.
    pub fn row<R: Default>(&mut self, add: impl FnOnce(&mut Part) -> R) -> R {
        self.block(Kind::Row, add).unwrap_or_default()
    }
    /// A row that goes on below when it is full.
    pub fn lines<R: Default>(&mut self, add: impl FnOnce(&mut Part) -> R) -> R {
        self.block(Kind::Lines, add).unwrap_or_default()
    }
    /// Things below each other, as one thing.
    pub fn stack<R: Default>(&mut self, add: impl FnOnce(&mut Part) -> R) -> R {
        self.block(Kind::Stack, add).unwrap_or_default()
    }
    /// A stack moved in from the left.
    pub fn indented<R: Default>(&mut self, by: f32, add: impl FnOnce(&mut Part) -> R) -> R {
        self.block(Kind::Indented(by), add).unwrap_or_default()
    }
    /// A stack in a box as wide as there is space.
    pub fn boxed<R: Default>(&mut self, frame: &Frame, add: impl FnOnce(&mut Part) -> R) -> R {
        self.block(Kind::Box(frame, true), add).unwrap_or_default()
    }
    /// The same, as wide as its contents.
    pub fn boxed_tight<R: Default>(&mut self, frame: &Frame, add: impl FnOnce(&mut Part) -> R) -> R {
        self.block(Kind::Box(frame, false), add).unwrap_or_default()
    }

    /// Fills `rect`, wherever that is, from its top. Takes no space here, and is not cut to it.
    pub fn at<R>(&mut self, rect: Rect, add: impl FnOnce(&mut Part) -> R) -> R {
        let name = self.count_name();
        add(&mut self.inner(name, Fill::Down, rect, 0.0, 0.0))
    }
    /// The same with a row just as high as `rect`.
    pub fn row_at<R>(&mut self, rect: Rect, add: impl FnOnce(&mut Part) -> R) -> R {
        let name = self.count_name();
        add(&mut self.inner(name, Fill::Right, rect, rect.height(), 0.0))
    }
    /// `n` of the same width beside each other. `add` gets the number of each.
    pub fn columns(&mut self, n: usize, mut add: impl FnMut(&mut Part, usize)) {
        let (name, room, gap) = (self.count_name(), self.room(), self.gaps.gap.x);
        let step = (room.width() + gap) / n as f32;
        let mut size = xy(room.width(), 0.0);
        for i in 0..n {
            let place = Rect::new(room.left_top() + xy(i as f32 * step, 0.0), xy(step - gap, room.height()));
            let mut column = self.inner(name.with(i), Fill::Down, place, 0.0, 0.0);
            add(&mut column, i);
            size.y = size.y.max(column.used().height());
        }
        self.take(size);
    }
    /// What `add` makes can be used only if `on` (and if this part can).
    pub fn only_if<R>(&mut self, on: bool, add: impl FnOnce(&mut Self) -> R) -> R {
        let before = self.on;
        self.on &= on;
        let r = add(self);
        self.on = before;
        r
    }

    /// None: it was not built.
    pub(crate) fn block<R>(&mut self, kind: Kind, add: impl FnOnce(&mut Part) -> R) -> Option<R> {
        let o = self.open(kind)?;
        let (fill, line, least) = match kind {
            Kind::Row => (Fill::Right, o.guess.y, self.gaps.least.y),
            Kind::Lines => (Fill::Lines, 0.0, self.gaps.least.y),
            _ => (Fill::Down, 0.0, 0.0),
        };
        let mut inner = self.inner(o.name, fill, o.inside, line, least);
        let r = add(&mut inner);
        // Not `size`: what was higher than its row was expected to be sticks out above.
        let used = inner.used().right_bottom() - o.inside.left_top();
        self.close(o, used);
        Some(r)
    }

    /// Decides where the contents go, or takes the space of a block that need not be built.
    fn open<'a>(&mut self, kind: Kind<'a>) -> Option<Open<'a>> {
        let (name, room, padding, time) = (self.count_name(), self.pen.room(), kind.padding(), self.gui.time());
        let (offered, known) = (room.width(), self.gui.blocks.get(&name).copied());
        let guess = known.map_or_else(
            || {
                let width = if matches!(kind, Kind::Box(_, true)) { offered } else { 0.0 };
                let row = if matches!(kind, Kind::Row | Kind::Lines) { self.gaps.least.y } else { 0.0 };
                xy(width, row + padding.size().y)
            },
            |b| b.size,
        );
        // Only looked up: its real size may need another place.
        let place = { self.pen }.next(guess, self.gaps.gap);

        let stays = |b: &Block| b.round == self.gui.round && time < b.wakes && b.offered == offered && !b.busy;
        if let Some(b) = known.filter(stays) {
            if !self.measuring && !place.grow(NEARNESS).overlaps(self.clip) && !self.gui.any_popup_open() {
                if b.wakes < f64::INFINITY {
                    self.gui.request_repaint_after(b.wakes - time);
                }
                self.take(b.size);
                return None;
            }
        }
        // In a row it may be higher than that is so far.
        let height = if self.pen.is_row() || self.pen.is_steady() { self.pen.bottom() - place.top } else { room.height() };
        let inside = Rect::new(place.left_top() + padding.left_top, xy(offered, height) - padding.size());
        let (widgets, tooltips, shapes) = (self.gui.widget_count(), self.gui.over.has_tooltip.len(), self.gui.list(self.layer).items.len());
        // What is asked for inside is known by itself.
        let repaint_after = self.gui.repaint_after.take();
        Some(Open { kind, name, guess, offered, inside, widgets, tooltips, shapes, repaint_after })
    }

    /// `used`: the size of its contents.
    fn close(&mut self, o: Open, used: Xy) {
        let mut size = used + o.kind.padding().size();
        if matches!(o.kind, Kind::Box(_, true)) && !self.measuring {
            size.x = size.x.max(o.offered);
        }
        let differs = |a: f32, b: f32| (a - b).abs() > SAME;
        let higher = differs(size.y, o.guess.y);
        if !higher && !differs(size.x, o.guess.x) {
            // Rounding must not make it creep.
            size = o.guess;
        } else if !self.measuring && ((higher && matches!(o.kind, Kind::Row)) || !self.pen.is_steady()) {
            self.gui.request_rebuild();
        }
        let wakes = self.gui.repaint_after.map_or(f64::INFINITY, |s| self.gui.time() + s);
        if let Some(s) = o.repaint_after {
            self.gui.request_repaint_after(s);
        }
        // Once the pointer has left, nobody waits for a tooltip in it any more.
        let busy = self.gui.uses_widget_since(o.widgets) || self.gui.over.has_tooltip.len() > o.tooltips;
        let b = Block { size, offered: o.offered, round: self.gui.round, busy, wakes };
        self.gui.blocks.insert(o.name, b);

        let place = self.take(size);
        if let Kind::Box(frame, _) = o.kind {
            // Painted when its size is known, but behind its contents.
            let all = self.gui.list(self.layer).items.len();
            frame.shapes(place).into_iter().flatten().for_each(|s| self.paint(s));
            let items = &mut self.gui.list(self.layer).items;
            let own = items.len() - all;
            items[o.shapes..].rotate_right(own);
            self.react_as(o.name, place, React::Point);
        }
    }

    /// A part that takes no space here.
    pub(crate) fn inner(&mut self, name: Id, fill: Fill, rect: Rect, line: f32, least: f32) -> Part<'_> {
        let mut pen = Pen::new(fill, rect, line, least);
        pen.wide = self.pen.wide;
        Part { gui: &mut *self.gui, pen, rest: None, name, counts: [0; 2], depth: self.depth + 1, last: rect, ..*self }
    }
}

/// Placing.
impl Part<'_> {
    /// Takes the next place for something that is only drawn. A pointer there is on it, not on
    /// what lies behind the surface.
    pub fn put(&mut self, size: Xy) -> Rect {
        self.widget(size, React::Point).0
    }
    /// Takes the place of the next thing. In an opened list that is as wide as the list.
    pub(crate) fn take(&mut self, size: Xy) -> Rect {
        let place = self.pen.next(size, self.gaps.gap);
        self.occupy(place);
        place
    }
    /// Takes just this place.
    pub(crate) fn occupy(&mut self, place: Rect) {
        self.pen.take(place, self.gaps.gap);
        self.last = place;
    }
    /// Where the last thing or block came out, whether it was built or not.
    pub fn last(&self) -> Rect {
        self.last
    }
    /// More space before what follows, besides the gap.
    pub fn space(&mut self, amount: f32) {
        self.pen.add_space(amount);
    }
    /// What follows in this row goes to its right end, the first thing outermost. Changes of
    /// `gaps` hold until `left`.
    pub fn right(&mut self) {
        if self.rest.is_none() {
            self.rest = Some((self.pen, self.gaps));
            let mut end = self.pen.other_end();
            end.wide = self.pen.wide;
            self.pen = end;
        }
    }
    /// What follows goes into what is left in the row again.
    pub fn left(&mut self) {
        if let Some((mut pen, gaps)) = self.rest.take() {
            pen.take_end(&self.pen, gaps.gap);
            (self.pen, self.gaps) = (pen, gaps);
        }
    }
    /// `right` for what is filled downwards: to the lower end, the first thing lowest.
    pub fn bottom(&mut self) {
        self.right();
    }
    /// `left` for what is filled downwards.
    pub fn top(&mut self) {
        self.left();
    }

    /// The space that is left.
    pub fn room(&self) -> Rect {
        self.pen.room()
    }
    pub fn width(&self) -> f32 {
        self.room().width()
    }
    pub fn height(&self) -> f32 {
        self.room().height()
    }
    /// What follows has this width at most.
    pub fn set_width(&mut self, width: f32) {
        self.pen.set_width(width);
    }
    /// What was taken, from both ends.
    pub(crate) fn used(&mut self) -> Rect {
        self.left();
        self.pen.used()
    }
    /// At least so much of its width counts as taken.
    pub(crate) fn reach(&mut self, width: f32) {
        self.pen.reach(width);
    }
    pub(crate) fn is_wide(&self) -> bool {
        self.pen.wide
    }
    pub(crate) fn set_wide(&mut self, wide: bool) {
        self.pen.wide = wide;
    }
    /// The width for a text that wraps.
    pub(crate) fn text_width(&self) -> f32 {
        // Not less than it was measured with.
        if self.one_row { f32::INFINITY } else { (self.width() + SAME).max(60.0) }
    }
    /// The size of a button around this.
    pub fn around(&self, contents: Xy) -> Xy {
        let s = contents + 2.0 * self.gaps.padding;
        xy(s.x, s.y.max(self.gaps.least.y))
    }
}

/// Names.
impl Part<'_> {
    /// The name the next unnamed thing will get.
    pub fn next_name(&self) -> Id {
        let end = usize::from(self.rest.is_some());
        self.name.with(2 * self.counts[end] + end as u32)
    }
    pub(crate) fn count_name(&mut self) -> Id {
        let id = self.next_name();
        self.counts[usize::from(self.rest.is_some())] += 1;
        id
    }
    /// What `add` makes in this part has names of its own, whatever is added above.
    pub fn named<R>(&mut self, name: Id, add: impl FnOnce(&mut Self) -> R) -> R {
        let before = (std::mem::replace(&mut self.name, name), std::mem::take(&mut self.counts));
        let r = add(self);
        (self.name, self.counts) = before;
        r
    }
    /// A name that stays the same whatever is added above. Parts beside each other share it
    /// (see `rename`).
    pub fn name(&self, name: impl Hash) -> Id {
        self.root.with((self.depth, 0_u8)).with(name)
    }
    /// The names given in this part from now on are its own: for parts of the same kind, with
    /// the same names in them.
    pub fn rename(&mut self, name: impl Hash) {
        self.root_names(self.name(name));
    }
    pub(crate) fn root_names(&mut self, id: Id) {
        (self.root, self.depth) = (id, 0);
    }
}

/// Seeing and reacting.
impl Part<'_> {
    /// Makes `place` a widget. It lies in front of what is there already.
    pub fn react(&mut self, place: Rect, how: React) -> Answer {
        let id = self.count_name();
        self.react_as(id, place, how)
    }
    pub fn react_as(&mut self, id: Id, place: Rect, how: React) -> Answer {
        self.gui.interact(id, place, self.clip, self.layer, how, self.on)
    }
    /// Takes the next place for something of just this size. The answer is that of the whole
    /// place, which is wider in an opened list.
    pub fn widget(&mut self, size: Xy, how: React) -> (Rect, Answer) {
        let place = self.take(size);
        (Rect::new(place.left_top(), size), self.react(place, how))
    }

    pub fn paint(&mut self, mut shape: Shape) {
        let pixel = 1.0 / self.gui.pixels_per_point();
        if self.measuring || !shape.bounds(pixel).overlaps(self.clip) {
            return;
        }
        if !self.on {
            let ground = self.gui.ground;
            shape.map_colors(|c| c.switched_off(ground));
        }
        if self.opacity < 1.0 {
            let k = self.opacity;
            shape.map_colors(|c| c.times(k));
        }
        let clip = self.clip;
        self.gui.list(self.layer).push(clip, shape);
    }
    /// Some of it can be seen.
    pub fn sees(&self, place: Rect) -> bool {
        place.overlaps(self.clip)
    }
    /// A pointer is there, and no opened list lies over it.
    pub fn is_pointer_in(&self, place: Rect) -> bool {
        self.gui.points_at(place.intersect(self.clip), self.layer)
    }
    pub fn clip(&self) -> Rect {
        self.clip
    }
    /// Nothing of what follows is seen outside `rect`.
    pub fn clip_to(&mut self, rect: Rect) {
        self.clip = self.clip.intersect(rect);
    }
    /// For `add` only.
    pub(crate) fn clipped<R>(&mut self, rect: Rect, add: impl FnOnce(&mut Self) -> R) -> R {
        let before = self.clip;
        self.clip_to(rect);
        let r = add(self);
        self.clip = before;
        r
    }
    /// What follows is there only by so much, from 0 to 1.
    pub fn fade(&mut self, k: f32) {
        self.opacity *= k;
    }
    pub fn layer(&self) -> Layer {
        self.layer
    }
    /// It is not switched off.
    pub fn is_on(&self) -> bool {
        self.on
    }
    pub(crate) fn is_measuring(&self) -> bool {
        self.measuring
    }
    /// It is not shown, only its size is asked for.
    pub(crate) fn only_measure(&mut self) {
        (self.measuring, self.on) = (true, false);
    }
}
