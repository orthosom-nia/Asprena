//! A part that shows some of its contents and scrolls: with the stick or the wheel, by
//! dragging the contents (thrown, they glide on), or by the bar at its edge.
//!
//! All that moves it is known before the contents are laid out, so they are where they belong
//! in the same frame. What moves by itself is worked out from the time that passed: it takes
//! the same way at any frame rate.

use std::hash::Hash;

use crate::answer::React;
use crate::color::Color;
use crate::draw::{Corners, Shape};
use crate::geom::{xy, Xy, Rect};
use crate::gui::{Id, Scroller};
use crate::layout::Fill;
use crate::part::Part;

/// The bar at rest: a hint that there is more.
const THIN: f32 = 3.0;
/// With the pointer near it.
const WIDE: f32 = 10.0;
/// The strip at the edge that belongs to the bar, and where it gets wide.
const CATCH: f32 = 14.0;
const NEAR: f32 = 28.0;
/// Contents stay clear of the strip.
const ROOM: f32 = CATCH + 2.0;
/// Long enough to be hit with a laser.
const SHORTEST_HANDLE: f32 = 36.0;
/// Two rows can be seen, however little space there is.
const SHORTEST: f32 = 60.0;
/// Contents are cut off this far outside, so that outlines at the edge stay whole.
const CLIP_MARGIN: f32 = 4.0;
/// Thrown contents lose two thirds of their speed in this time (seconds).
const GLIDE: f64 = 0.35;
/// In points per second: a slower throw is none, a gliding page this slow has stopped, and
/// none goes faster.
const THROW: f32 = 120.0;
const STOPPED: f32 = 15.0;
const FASTEST: f32 = 5000.0;
/// Two thirds of the way to where it should go take this long (seconds).
const EASE: f64 = 0.05;

/// Colours of the bar; it is fainter while it is not used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollStyle {
    pub ground: Color,
    pub handle: Color,
    pub hovered: Color,
    pub pressed: Color,
}

impl Default for ScrollStyle {
    fn default() -> Self {
        let gray = |v| Color::rgb(v, v, v);
        Self { ground: gray(10), handle: gray(180), hovered: gray(240), pressed: Color::WHITE }
    }
}

/// How it moves by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Motion {
    #[default]
    Still,
    /// To this offset.
    To(f32),
    /// Thrown: points per second.
    Glide(f32),
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct State {
    /// How far the contents are moved up or left.
    offset: f32,
    motion: Motion,
    /// The time up to which it has moved.
    moved_at: f64,
    /// Where on the handle of the bar it is held.
    held_at: Option<f32>,
    /// As it came out in the last frame.
    view: Option<Rect>,
    total: f32,
}

/// A finite, non-negative length; anything else (NaN, infinite, negative)
/// is no length at all, so it cannot poison the offset for good.
fn sane_len(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

impl State {
    fn furthest(&self, axis: usize) -> f32 {
        self.view.map_or(0.0, |v| (sane_len(self.total) - sane_len(along(v.size(), axis))).max(0.0))
    }
    fn start(&mut self, motion: Motion, time: f64) {
        // A non-finite target or clock would stick in the state; refuse both.
        let motion = match motion {
            Motion::To(to) if !to.is_finite() => Motion::Still,
            Motion::Glide(v) if !v.is_finite() => Motion::Still,
            m => m,
        };
        self.motion = motion;
        if time.is_finite() {
            self.moved_at = time;
        }
    }
    /// Up to `time`.
    fn advance(&mut self, time: f64) {
        if !self.offset.is_finite() {
            (self.offset, self.motion) = (0.0, Motion::Still);
        }
        if !time.is_finite() || time < self.moved_at {
            // A clock going backwards (or nowhere) moves nothing, and
            // moved_at stays put so the interval is not counted twice
            // when time comes back.
            return;
        }
        let passed = time - std::mem::replace(&mut self.moved_at, time);
        match self.motion {
            Motion::Still => {}
            Motion::To(to) => {
                self.offset = to + (self.offset - to) * (-passed / EASE).exp() as f32;
                if (self.offset - to).abs() < 0.5 {
                    (self.offset, self.motion) = (to, Motion::Still);
                }
            }
            Motion::Glide(speed) => {
                let left = (-passed / GLIDE).exp() as f32;
                self.offset += speed * GLIDE as f32 * (1.0 - left);
                let speed = speed * left;
                self.motion = if speed.abs() < STOPPED { Motion::Still } else { Motion::Glide(speed) };
            }
        }
    }
    /// It ends where the contents do.
    fn keep_inside(&mut self, furthest: f32) {
        let furthest = sane_len(furthest);
        if !self.offset.is_finite() {
            (self.offset, self.motion) = (0.0, Motion::Still);
            return;
        }
        let inside = self.offset.clamp(0.0, furthest);
        if inside != self.offset {
            (self.offset, self.motion) = (inside, Motion::Still);
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Scroll {
    /// Index of the axis: 0 is x.
    axis: usize,
    max: f32,
    shrink: [bool; 2],
    offset: Option<f32>,
    over: bool,
}

impl Scroll {
    pub const fn vertical() -> Self {
        Self { axis: 1, max: f32::INFINITY, shrink: [true, true], offset: None, over: false }
    }
    pub const fn horizontal() -> Self {
        Self { axis: 0, ..Self::vertical() }
    }
    /// The greatest height (width of a horizontal one).
    pub const fn max(mut self, length: f32) -> Self {
        self.max = length;
        self
    }
    /// Whether it gets smaller than the space there is, when its contents are: [x, y].
    pub const fn shrink(mut self, shrink: [bool; 2]) -> Self {
        self.shrink = shrink;
        self
    }
    /// The contents have a margin of their own where the bar is.
    pub const fn over(mut self) -> Self {
        self.over = true;
        self
    }
    /// Scrolls to this place. A non-finite offset is ignored.
    pub const fn offset(mut self, offset: f32) -> Self {
        self.offset = Some(offset);
        self
    }

    fn show<R>(&self, part: &mut Part, name: impl Hash, add: impl FnOnce(&mut Part) -> R) -> R {
        let d = self.axis;
        let id = part.name(name);
        let time = part.gui.time();
        let mut s = part.gui.kept.scrolls.get(&id).copied().unwrap_or_default();
        self.move_it(part, id, &mut s, time);

        // ---- The contents
        let outer = part.room();
        let length = view_length(along(outer.size(), d), self.max);
        let start = span(outer, d).0;
        let view = with_span(outer, d, (start, start + length));
        let seen = with_span(part.clip(), d, (start - CLIP_MARGIN, start + length + CLIP_MARGIN)).intersect(part.clip());
        let room = if self.over || s.furthest(d) <= 0.0 { 0.0 } else { ROOM };
        let (left, right) = span(view, 1 - d);
        let place = with_span(view, 1 - d, (left, (right - room).max(left)));
        let mut contents = part.inner(id, Fill::Down, place.shifted(-on_axis(s.offset, d)), 0.0, 0.0);
        contents.root_names(id);
        contents.clip_to(seen);
        // What lies around this area is for the one around it.
        let outside = contents.gui.reveal.take();
        let inner = add(&mut contents);
        let used_raw = contents.used().size() + on_axis(room, 1 - d);
        // Contents reporting a NaN / infinite / negative size must not
        // reach view/total, where it would stick.
        let used = xy(sane_len(used_raw.x), sane_len(used_raw.y));
        let gap = {
            let g = along(contents.gaps.gap, d);
            if g.is_finite() { g } else { 0.0 }
        };
        let wanted = std::mem::replace(&mut part.gui.reveal, outside);

        let mut size = [0.0; 2];
        for (i, size) in size.iter_mut().enumerate() {
            let (space, used) = (along(view.size(), i), along(used, i));
            *size = match (i == d, self.shrink[i]) {
                (true, true) => space.min(used),
                (true, false) => space,
                (false, true) => used,
                (false, false) => space.max(used),
            };
        }
        let view = Rect::new(view.left_top(), xy(size[0], size[1]));
        let before = s.furthest(d);
        (s.view, s.total) = (Some(view), along(used, d));
        let furthest = s.furthest(d);
        let laid_out_at = s.offset;
        s.keep_inside(furthest);
        if furthest <= 0.0 {
            // Nothing to scroll: a motion left over would ask for a repaint for ever,
            // and jump when the contents grow again.
            s.motion = Motion::Still;
        }
        if s.offset != laid_out_at {
            // There is less than before.
            part.gui.request_rebuild();
        }
        if (furthest > 0.0) != (before > 0.0) {
            // The bar comes or goes.
            part.gui.request_rebuild();
        }

        if let Some(r) = wanted {
            let ((a, b), (from, to)) = (span(r, d), span(seen, d));
            let by = if b + gap > to { (b + gap - to).min(a - gap - from) } else { (a - gap - from).min(0.0) };
            if by != 0.0 && (a - gap < from || b + gap > to) {
                let target = (s.offset + by).clamp(0.0, furthest);
                if target != s.offset {
                    s.start(Motion::To(target), time);
                } else {
                    s.motion = Motion::Still;
                }
            }
        }
        if s.motion != Motion::Still {
            part.gui.request_repaint();
        }
        if furthest > 0.0 {
            if part.is_on() && !part.is_measuring() {
                let (rect, layer, can) = (view.intersect(part.clip()), part.layer(), (s.offset > 0.5, s.offset < furthest - 0.5));
                part.gui.can_scroll(Scroller { id, page: id.with("page"), bar: id.with("bar"), axis: d, rect, layer, can });
            }
            self.bar(part, id, &s, view);
        }
        part.occupy(view);
        part.gui.kept.scrolls.insert(id, s);
        inner
    }

    /// By itself, or by what the user does.
    fn move_it(&self, part: &mut Part, id: Id, s: &mut State, time: f64) {
        let d = self.axis;
        // A non-finite value let into the offset would stay there for good
        // (clamping lets NaN through), so non-finite inputs below are
        // ignored at the door rather than clamped to an end.
        if !s.offset.is_finite() {
            (s.offset, s.motion) = (0.0, Motion::Still);
        }
        if let Some(offset) = self.offset.filter(|offset| offset.is_finite()) {
            (s.offset, s.motion) = (offset, Motion::Still);
        }
        let furthest = s.furthest(d);
        let Some(view) = s.view.filter(|_| furthest > 0.0) else {
            s.held_at = None;
            return;
        };
        s.advance(time);
        if !part.is_on() {
            s.held_at = None;
            s.keep_inside(furthest);
            return;
        }

        let (stick, notches) = part.gui.turned(id);
        if stick != 0.0 && stick.is_finite() {
            (s.offset, s.motion) = (s.offset - stick, Motion::Still);
        }
        if notches != 0.0 && notches.is_finite() {
            let from = if let Motion::To(to) = s.motion { to } else { s.offset };
            let target = (from - notches).clamp(0.0, furthest);
            if target != s.offset {
                s.start(Motion::To(target), time);
            } else {
                s.motion = Motion::Still;
            }
        }

        // Behind the contents: what cannot be dragged itself drags all of it.
        let page = id.with("page");
        let r = part.react_as(page, view, React::Drag);
        if part.gui.is_newly_held(page) {
            if matches!(s.motion, Motion::Glide(v) if v.abs() > THROW) {
                // It was pressed to stop it, not to click what just came along.
                part.gui.forbid_click(page);
            }
            s.motion = Motion::Still;
        }
        let by = along(r.drag.by, d);
        if by.is_finite() {
            s.offset -= by;
        }
        if let Some(hand) = r.hand.filter(|_| r.drag.ended) {
            let speed = -along(part.gui.pointer(hand).velocity(), d);
            if speed.is_finite() && speed.abs() > THROW {
                s.start(Motion::Glide(speed.clamp(-FASTEST, FASTEST)), time);
            }
        }

        // The bar.
        let bar = id.with("bar");
        if part.gui.is_newly_held(bar) {
            s.held_at = None;
        }
        if let Some(p) = part.gui.dragged_to(bar) {
            let track = Track::of(view, d, s.total);
            let (at, from) = (along(p, d), track.handle(s.offset));
            if at.is_finite() {
                // Beside the handle: its middle comes to the pointer.
                let held_at = *s.held_at.get_or_insert(if (from..=from + track.handle).contains(&at) { at - from } else { track.handle / 2.0 });
                (s.offset, s.motion) = (track.offset(at - held_at), Motion::Still);
            }
        } else {
            // Not dragging the bar this frame: the grab point is stale and
            // must not offset the next drag that starts without a fresh
            // newly-held frame.
            s.held_at = None;
        }
        s.keep_inside(furthest);
    }

    /// Lies over the edge of the contents.
    fn bar(&self, part: &mut Part, id: Id, s: &State, view: Rect) {
        let (d, across) = (self.axis, 1 - self.axis);
        // Never past what can be seen.
        let edge = span(view, across).1.min(span(part.clip(), across).1);
        let strip = |width: f32| with_span(view, across, (edge - width, edge));
        let r = part.react_as(id.with("bar"), strip(CATCH), if part.is_on() { React::Drag } else { React::Point });
        let near = part.is_on() && (r.held || r.pointed || part.is_pointer_in(strip(NEAR)));
        let seconds = part.gui.animation_time;
        let open = {
            let o = part.gui.animate_soft(id.with("near"), near, seconds);
            if o.is_finite() { o.clamp(0.0, 1.0) } else { 0.0 }
        };
        if !part.sees(view) {
            return;
        }
        let track = Track::of(view, d, s.total);
        let place = strip(THIN + (WIDE - THIN) * open);
        let from = track.handle(s.offset);
        let handle = with_span(place, d, (from, from + track.handle));
        let round = |r: Rect| Corners::all(0.5 * along(r.size(), across));
        let style = part.gui.scroll_style;
        if open > 0.0 {
            part.paint(Shape::rect_filled(place, round(place), style.ground.times(0.7 * open)));
        }
        let color = match () {
            _ if r.held => style.pressed,
            _ if near => style.hovered,
            _ => style.handle,
        };
        part.paint(Shape::rect_filled(handle, round(handle), color.times(0.35 + 0.65 * open)));
    }
}

impl Part<'_> {
    /// Shows some of what `add` makes, and scrolls. `name` must differ from that of other areas in
    /// the same part.
    pub fn scroll<R>(&mut self, how: Scroll, name: impl Hash, add: impl FnOnce(&mut Part) -> R) -> R {
        how.show(self, name, add)
    }
}

/// How long the view is: at least SHORTEST so two rows show, but never
/// more than the caller's max -- max is the contract, so a max under
/// SHORTEST wins. A NaN max is no limit; a negative one is zero.
fn view_length(offered: f32, max: f32) -> f32 {
    let max = if max.is_nan() { f32::INFINITY } else { max.max(0.0) };
    sane_len(offered).max(SHORTEST).min(max)
}

/// What the handle of a bar moves on.
struct Track {
    start: f32,
    handle: f32,
    /// How far it can go, and how far the contents then go.
    way: f32,
    furthest: f32,
}

impl Track {
    fn of(view: Rect, axis: usize, total: f32) -> Self {
        let total = sane_len(total);
        let (start, end) = span(view, axis);
        let length = sane_len(end - start);
        let handle = (length * length / total).max(SHORTEST_HANDLE).min(0.8 * length);
        Self { start, handle, way: length - handle, furthest: total - length }
    }
    /// Where it starts.
    fn handle(&self, offset: f32) -> f32 {
        self.start + offset / self.furthest * self.way
    }
    fn offset(&self, handle: f32) -> f32 {
        (handle - self.start) / self.way * self.furthest
    }
}

fn along(v: Xy, axis: usize) -> f32 {
    [v.x, v.y][axis]
}

fn on_axis(v: f32, axis: usize) -> Xy {
    if axis == 0 {
        xy(v, 0.0)
    } else {
        xy(0.0, v)
    }
}

fn span(r: Rect, axis: usize) -> (f32, f32) {
    (along(r.left_top(), axis), along(r.right_bottom(), axis))
}

fn with_span(r: Rect, axis: usize, (from, to): (f32, f32)) -> Rect {
    let set = |p: Xy, v: f32| if axis == 0 { xy(v, p.y) } else { xy(p.x, v) };
    Rect::corners(set(r.left_top(), from), set(r.right_bottom(), to))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Hand;
    use crate::gui::{Gui, Layer};
    use crate::input::{Button, Event};
    use crate::text::{FixedWidth, Text};

    const VIEW: f32 = 200.0;

    /// 30 rows of 32 each, and before them a list of its own, 100 high, with 10 such rows.
    struct Page {
        g: Gui,
        time: f64,
        inner: bool,
        /// The first row, the first of the inner list, and what was clicked.
        top: f32,
        inner_top: f32,
        clicked: Option<usize>,
        again: bool,
    }

    impl Page {
        fn new(inner: bool) -> Self {
            let mut p = Self { g: Gui::new(Text::shared(FixedWidth)), time: 0.0, inner, top: 0.0, inner_top: 0.0, clicked: None, again: false };
            p.g.spacing.gap = xy(0.0, 0.0);
            p.g.animation_time = 0.0;
            (0..3).for_each(|_| p.frame(0.1, vec![]));
            p
        }
        fn frame(&mut self, passed: f64, mut events: Vec<Event>) {
            self.time += passed;
            self.clicked = None;
            loop {
                self.g.begin(self.time, 1.0, std::mem::take(&mut events));
                let p = &mut self.g.part("main", Layer::MAIN, Rect::new(xy(0.0, 0.0), xy(300.0, VIEW)));
                let (inner, top, inner_top, clicked) = (self.inner, &mut self.top, &mut self.inner_top, &mut self.clicked);
                p.scroll(Scroll::vertical(), "page", |p| {
                    *top = p.room().top;
                    if inner {
                        p.scroll(Scroll::vertical().max(100.0), "list", |p| {
                            *inner_top = p.room().top - *top;
                            (0..10).for_each(|_| {
                                p.widget(xy(250.0, 32.0), React::Click);
                            });
                        });
                    }
                    for i in 0..30 {
                        if p.widget(xy(250.0, 32.0), React::Click).1.clicked {
                            *clicked = Some(i);
                        }
                    }
                });
                let out = self.g.end();
                self.again = out.repaint_after == Some(0.0);
                if !out.rebuild {
                    break;
                }
            }
        }
        fn button(&mut self, x: f32, y: f32, pressed: bool) {
            self.frame(0.01, vec![Event::PointerButton { hand: Hand::MOUSE, pos: xy(x, y), button: Button::Primary, pressed }]);
        }
        fn go(&mut self, x: f32, y: f32) {
            self.frame(0.01, vec![Event::PointerMoved(Hand::MOUSE, xy(x, y))]);
        }
        fn settle(&mut self, step: f64) -> f64 {
            let from = self.time;
            while self.again {
                self.frame(step, vec![]);
                assert!(self.time - from < 5.0);
            }
            self.time - from
        }
    }

    /// Also where no hand has been yet: the stick goes to Asprena or the game before the screen
    /// sees the hand come.
    #[test]
    fn only_a_list_can_scroll() {
        let mut p = Page::new(false);
        p.frame(0.01, vec![]);
        assert!(p.g.can_scroll_at(xy(100.0, 100.0)));
        assert!(!p.g.can_scroll_at(xy(100.0, 1000.0)));
    }

    #[test]
    fn the_stick_moves_it_at_once_and_a_notch_smoothly() {
        let mut p = Page::new(false);
        p.go(100.0, 100.0);
        p.frame(0.01, vec![Event::Scroll(Hand::MOUSE, xy(0.0, -25.0))]);
        assert_eq!(p.top, -25.0, "in the same frame");
        p.settle(0.01);
        p.frame(0.01, vec![Event::Notch(xy(0.0, -40.0))]);
        p.frame(0.01, vec![Event::Notch(xy(0.0, -40.0))]);
        assert!(p.top < -25.0 && p.top > -65.0, "{}", p.top);
        assert!(p.settle(0.01) < 0.4);
        assert_eq!(p.top, -105.0, "both count in full");
        p.frame(0.01, vec![Event::Scroll(Hand::MOUSE, xy(0.0, 500.0))]);
        assert_eq!(p.top, 0.0);
        p.frame(0.01, vec![Event::Scroll(Hand::MOUSE, xy(0.0, -5000.0))]);
        assert_eq!(p.top, VIEW - 960.0);
    }

    #[test]
    fn a_trembling_press_on_a_row_clicks_it_and_does_not_move_the_page() {
        let mut p = Page::new(false);
        p.button(100.0, 80.0, true);
        for i in 0..200 {
            p.go(100.0 + 15.0 * (i as f32).sin(), 80.0 + 15.0 * (i as f32 * 1.7).cos());
            assert_eq!(p.top, 0.0);
        }
        p.button(110.0, 95.0, false);
        assert_eq!((p.clicked, p.top), (Some(2), 0.0));
    }

    #[test]
    fn a_thrown_page_glides_as_far_at_any_frame_rate() {
        let mut ends = Vec::new();
        for step in [0.004, 0.011, 0.033] {
            let mut p = Page::new(false);
            p.button(100.0, 180.0, true);
            for i in 1..=12 {
                p.go(100.0, 180.0 - 10.0 * i as f32);
            }
            let dragged = p.top;
            assert!(dragged < -60.0, "{dragged}");
            p.button(100.0, 60.0, false);
            assert_eq!(p.clicked, None);
            p.settle(step);
            assert!(p.top < dragged - 100.0, "{}", p.top);
            ends.push(p.top);
        }
        assert!(ends.iter().all(|e| (e - ends[0]).abs() < 3.0), "{ends:?}");
    }

    #[test]
    fn a_list_is_scrolled_by_one_hand_at_a_time() {
        let mut p = Page::new(false);
        let left = |y: f32| Event::Scroll(Hand::Left, xy(0.0, y));
        let button = |hand, x: f32, y: f32, pressed| Event::PointerButton { hand, pos: xy(x, y), button: Button::Primary, pressed };
        p.frame(0.01, vec![Event::PointerMoved(Hand::Left, xy(100.0, 100.0)), Event::PointerMoved(Hand::MOUSE, xy(100.0, 60.0))]);
        p.frame(0.01, vec![left(-20.0), Event::Scroll(Hand::MOUSE, xy(0.0, -30.0))]);
        assert_eq!(p.top, -20.0, "both sticks");
        // The other hand cannot take the bar meanwhile, but a row.
        p.button(258.0, 150.0, true);
        assert_eq!(p.top, -20.0);
        p.button(258.0, 150.0, false);
        p.button(100.0, 100.0, true);
        p.frame(0.01, vec![left(-3.0), button(Hand::MOUSE, 100.0, 100.0, false)]);
        assert!(p.clicked.is_some());
        // After a pause it is free: one drags it, and the other neither turns nor drags it.
        p.frame(0.5, vec![]);
        p.button(100.0, 180.0, true);
        p.go(100.0, 140.0);
        let top = p.top;
        assert_eq!(top, -63.0);
        p.frame(0.01, vec![left(-20.0)]);
        p.frame(0.01, vec![button(Hand::Left, 100.0, 60.0, true)]);
        p.frame(0.01, vec![Event::PointerMoved(Hand::Left, xy(100.0, 10.0))]);
        assert_eq!(p.top, top);
        p.go(100.0, 120.0);
        assert_eq!(p.top, top - 20.0);
        p.frame(0.01, vec![button(Hand::Left, 100.0, 10.0, false)]);
        assert_eq!((p.clicked, p.top), (None, top - 20.0));
    }

    #[test]
    fn a_page_whose_press_was_cancelled_stays_where_it_is() {
        for end in [Event::PointerCancelled(Hand::MOUSE), Event::PointerGone(Hand::MOUSE), Event::Key { key: crate::Key::Escape, pressed: true, modifiers: Default::default() }] {
            let mut p = Page::new(false);
            p.button(100.0, 180.0, true);
            for i in 1..=12 {
                p.go(100.0, 180.0 - 10.0 * i as f32);
            }
            let top = p.top;
            assert!(top < -60.0);
            p.frame(0.01, vec![end]);
            p.go(100.0, 50.0);
            p.button(100.0, 50.0, false);
            p.settle(0.01);
            assert_eq!((p.top, p.clicked), (top, None));
        }
    }

    #[test]
    fn a_press_stops_a_gliding_page_and_clicks_nothing() {
        let mut p = Page::new(false);
        p.button(100.0, 180.0, true);
        for i in 1..=12 {
            p.go(100.0, 180.0 - 10.0 * i as f32);
        }
        p.button(100.0, 60.0, false);
        (0..5).for_each(|_| p.frame(0.01, vec![]));
        p.button(100.0, 60.0, true);
        let top = p.top;
        p.button(100.0, 60.0, false);
        p.settle(0.01);
        assert_eq!((p.clicked, p.top), (None, top));
        p.button(100.0, 60.0, true);
        p.button(100.0, 60.0, false);
        assert!(p.clicked.is_some(), "the next press is one");
    }

    #[test]
    fn the_bar_takes_the_page_from_end_to_end() {
        let mut p = Page::new(false);
        p.go(258.0, 10.0);
        // Held anywhere on the handle.
        p.button(258.0, 10.0, true);
        assert_eq!(p.top, 0.0);
        p.go(258.0, 60.0);
        let middle = p.top;
        assert!(middle < -100.0 && middle > -760.0, "{middle}");
        p.go(20.0, 400.0);
        assert_eq!(p.top, VIEW - 960.0, "also when the laser slides off it");
        p.go(20.0, -50.0);
        assert_eq!(p.top, 0.0);
        p.button(20.0, -50.0, false);
        assert_eq!(p.clicked, None);
        // Beside the handle: it comes there.
        p.button(258.0, 100.0, true);
        assert!((p.top - (VIEW - 960.0) / 2.0).abs() < 1.0, "{}", p.top);
    }

    #[test]
    fn one_turn_of_the_stick_stays_with_one_list() {
        let mut p = Page::new(true);
        p.go(100.0, 50.0);
        let turn = |p: &mut Page, by: f32| p.frame(0.011, vec![Event::Scroll(Hand::MOUSE, xy(0.0, by))]);
        (0..60).for_each(|_| turn(&mut p, -10.0));
        assert_eq!((p.inner_top, p.top), (-220.0, 0.0), "the inner one, and at its end not the page");
        p.frame(0.5, vec![]);
        (0..30).for_each(|_| turn(&mut p, -10.0));
        assert_eq!((p.inner_top, p.top), (-220.0, -300.0), "after a pause the page");
        p.frame(0.5, vec![]);
        (0..30).for_each(|_| turn(&mut p, 10.0));
        assert_eq!((p.inner_top, p.top), (-220.0, 0.0), "also when the list comes under the pointer");
    }

    #[test]
    fn contents_stay_clear_of_the_bar() {
        let mut g = Gui::new(Text::shared(FixedWidth));
        let mut show = |time: f64, rows: usize, over: bool| {
            let mut width = 0.0;
            loop {
                g.begin(time, 1.0, vec![]);
                let p = &mut g.part("main", Layer::MAIN, Rect::new(xy(0.0, 0.0), xy(300.0, VIEW)));
                let s = if over { Scroll::vertical().over() } else { Scroll::vertical() };
                p.scroll(s, "page", |p| {
                    width = p.width();
                    p.space(rows as f32 * 32.0);
                });
                if !g.end().rebuild {
                    return width;
                }
            }
        };
        assert_eq!([show(0.0, 3, false), show(0.1, 30, false), show(0.2, 30, true), show(0.3, 3, false)], [300.0, 300.0 - ROOM, 300.0, 300.0]);
    }

    #[test]
    fn what_should_be_seen_comes_into_sight() {
        let mut g = Gui::new(Text::shared(FixedWidth));
        let mut top = 0.0;
        for i in 0..100 {
            g.begin(f64::from(i) * 0.011, 1.0, vec![]);
            let p = &mut g.part("main", Layer::MAIN, Rect::new(xy(0.0, 0.0), xy(300.0, VIEW)));
            p.scroll(Scroll::vertical(), "page", |p| {
                top = p.room().top;
                (0..20).for_each(|_| p.space(40.0));
                p.put(xy(100.0, 40.0));
                if i == 5 {
                    p.gui.reveal = Some(Rect::new(xy(0.0, top + 400.0), xy(100.0, 20.0)));
                }
            });
            g.end();
        }
        let bottom = top + 420.0;
        assert!(bottom <= VIEW && bottom > VIEW - 30.0, "{bottom}");
    }

    /// One list of `rows` 32 high in a view of 200, with a gap of 10.
    struct List {
        g: Gui,
        top: f32,
    }

    impl List {
        fn new() -> Self {
            let mut g = Gui::new(Text::shared(FixedWidth));
            g.spacing.gap = xy(0.0, 10.0);
            g.animation_time = 0.0;
            Self { g, top: 0.0 }
        }
        /// Returns whether it asks to be drawn again at once.
        fn frame(&mut self, time: f64, rows: usize, mut events: Vec<Event>, reveal: Option<Rect>, offset: Option<f32>) -> bool {
            let Self { g, top } = self;
            loop {
                g.begin(time, 1.0, std::mem::take(&mut events));
                let p = &mut g.part("main", Layer::MAIN, Rect::new(xy(0.0, 0.0), xy(300.0, VIEW)));
                let mut how = Scroll::vertical();
                if let Some(offset) = offset {
                    how = how.offset(offset);
                }
                p.scroll(how, "page", |p| {
                    *top = p.room().top;
                    p.space(rows as f32 * 32.0);
                    if let Some(r) = reveal {
                        p.gui.reveal = Some(r);
                    }
                });
                let out = g.end();
                if !out.rebuild {
                    return out.repaint_after == Some(0.0);
                }
            }
        }
    }

    #[test]
    fn a_list_that_comes_to_fit_stops_moving() {
        let mut l = List::new();
        l.frame(0.0, 30, vec![Event::PointerMoved(Hand::MOUSE, xy(100.0, 100.0))], None, None);
        // The wheel starts it towards 500 in the frame the contents shrink to fit:
        // no repaint for ever, and no jump when they grow again, however long after.
        assert_eq!((l.top, l.frame(0.01, 3, vec![Event::Notch(xy(0.0, -500.0))], None, None)), (0.0, false));
        assert_eq!((l.top, l.frame(10.0, 30, vec![], None, None)), (0.0, false));
        // Revealing something in a list that fits starts nothing either.
        let below = Rect::new(xy(0.0, 300.0), xy(100.0, 20.0));
        assert_eq!((l.top, l.frame(10.01, 3, vec![], Some(below), None)), (0.0, false));
    }

    #[test]
    fn a_nan_does_not_stick_to_the_offset() {
        let mut p = Page::new(false);
        p.go(100.0, 100.0);
        p.frame(0.01, vec![Event::Scroll(Hand::MOUSE, xy(0.0, f32::NAN))]);
        assert_eq!(p.top, 0.0);
        p.frame(0.01, vec![Event::Notch(xy(0.0, f32::NAN))]);
        assert_eq!((p.top, p.again), (0.0, false));
        p.frame(0.01, vec![Event::Scroll(Hand::MOUSE, xy(0.0, -25.0))]);
        assert_eq!(p.top, -25.0, "still scrolls after");

        let mut l = List::new();
        l.frame(0.0, 30, vec![], None, Some(50.0));
        assert_eq!(l.top, -50.0);
        l.frame(0.01, 30, vec![], None, Some(f32::NAN));
        assert_eq!(l.top, -50.0, "a forced NaN offset is ignored");
    }

    #[test]
    fn max_wins_over_the_shortest_view() {
        assert_eq!(view_length(200.0, 30.0), 30.0);
        assert_eq!(view_length(10.0, f32::INFINITY), SHORTEST);
        assert_eq!(view_length(10.0, 100.0), SHORTEST, "outer < SHORTEST, max above it: as before");
        assert_eq!(view_length(f32::NAN, 100.0), SHORTEST);
        assert_eq!(view_length(200.0, f32::NAN), 200.0);
        assert_eq!(view_length(200.0, -5.0), 0.0);
    }

    #[test]
    fn a_backwards_clock_does_not_double_count() {
        let mut s = State { offset: 0.0, ..Default::default() };
        s.start(Motion::Glide(1000.0), 10.0);
        s.advance(9.0);
        assert_eq!((s.offset, s.moved_at), (0.0, 10.0));
        s.advance(10.1);
        let once = s.offset;
        assert!(once > 0.0);
        s.advance(f64::NAN);
        assert_eq!(s.offset, once);
        // NaN state heals instead of sticking.
        s.offset = f32::NAN;
        s.keep_inside(100.0);
        assert_eq!(s.offset, 0.0);
        s.offset = f32::INFINITY;
        s.keep_inside(f32::INFINITY);
        assert_eq!(s.offset, 0.0);
    }

    #[test]
    fn what_is_revealed_keeps_the_gap_from_the_edge() {
        let mut l = List::new();
        l.frame(0.0, 30, vec![], None, None);
        // Seen, but only 5 from the bottom edge: less than the gap of 10.
        let near = Rect::new(xy(0.0, 185.0), xy(100.0, 10.0));
        l.frame(0.01, 30, vec![], Some(near), None);
        for i in 2..40 {
            if !l.frame(f64::from(i) * 0.01, 30, vec![], None, None) {
                break;
            }
        }
        assert_eq!(l.top, -5.0);
    }
}
