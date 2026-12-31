//! What lies over a screen: an opened list, and a tooltip.
//!
//! What was never shown is measured first, and the frame built once more before anyone sees
//! it. A press beside an open list closes it and does nothing else, so that a laser that
//! missed the list presses nothing behind it.

use crate::answer::{Answer, React};
use crate::geom::{xy, Xy, Rect};
use crate::gui::{Gui, Id, Layer};
use crate::hash::Map;
use crate::input::{Hand, Key};
use crate::part::{Kind, Part};

/// The pointer rests this long (seconds) on a widget before its tooltip shows …
const DELAY: f64 = 0.5;
/// … unless another one was there this short a time ago.
const GRACE: f64 = 0.25;
const TOOLTIP_WIDTH: f32 = 480.0;
/// Between a tooltip and what it belongs to.
const GAP: f32 = 6.0;
/// How much of it is there from the start, when it appears.
const FIRST: f32 = 0.3;
/// Remembered popup/tooltip sizes kept. At most one popup and one tooltip are open at once,
/// and a screen has a few dozen targets, so 128 covers well over a full screen without growing forever.
const MAX_KEPT: usize = 128;

/// A list that is open.
#[derive(Clone, Copy, Debug)]
struct Open {
    id: Id,
    /// Where the list and what opened it are; None before it was shown.
    places: Option<(Rect, Rect)>,
    /// In this frame; or it was only opened in it.
    shown: bool,
}

/// Kept of all that ever was over the screen.
#[derive(Clone, Copy, Debug)]
struct Kept {
    size: Xy,
    /// When it appeared.
    since: f64,
    /// The last frame it was there.
    frame: u64,
}

#[derive(Debug, Default)]
pub(crate) struct Over {
    frame: u64,
    open: Option<Open>,
    kept: Map<Id, Kept>,
    /// What the tooltip that shows belongs to, and the hand that rests on it.
    tip: Option<(Id, Hand)>,
    /// What a pointer is on and would get one, as asked for in this frame.
    pub has_tooltip: Vec<Id>,
    /// For each hand: when its last one went away because the pointer did.
    tip_left_at: [Option<f64>; 2],
    /// It clicked that: it has not to be told what it is, until the pointer comes back to it.
    known: [Option<Id>; 2],
}

impl Over {
    /// The pointer of `hand` now is on these; `quiet`: it does nothing but point.
    pub fn follow(&mut self, hand: Hand, hovered: &[Id], quiet: bool, time: f64) {
        let mine = self.tip.filter(|t| t.1 == hand);
        let (left_at, known) = (&mut self.tip_left_at[hand as usize], &mut self.known[hand as usize]);
        if !quiet {
            *left_at = None;
        } else if mine.is_some_and(|(id, _)| !hovered.contains(&id)) {
            *left_at = Some(time);
        }
        if mine.is_some_and(|(id, _)| !quiet || !hovered.contains(&id)) {
            self.tip = None;
        }
        *known = known.filter(|id| hovered.contains(id));
    }
    pub fn frame(&self) -> u64 {
        self.frame
    }
    pub fn clear_cache(&mut self) {
        self.kept.clear();
        self.kept.shrink_to_fit();
        self.has_tooltip.clear();
        self.has_tooltip.shrink_to_fit();
    }
    pub fn end_frame(&mut self) {
        let current = self.frame;
        self.frame += 1;
        // Its owner is gone, for instance with the page it was on.
        self.open = self.open.filter(|o| o.shown).map(|o| Open { shown: false, ..o });
        if self.kept.len() > MAX_KEPT {
            let mut frames: Vec<u64> = self.kept.values().map(|k| k.frame).collect();
            let (_, mid, _) = frames.select_nth_unstable(MAX_KEPT / 2);
            let cutoff = *mid;
            self.kept.retain(|_, k| k.frame > cutoff || k.frame >= current);
        }
    }
    /// An open list is in front of `layer` at `p`.
    pub fn covers(&self, layer: Layer, p: Xy) -> bool {
        layer < Layer::POPUP && self.open.and_then(|o| o.places).is_some_and(|(list, _)| !list.is_empty() && list.contains(p))
    }
    /// A press at `p` is meant to close the list.
    pub fn is_beside(&self, p: Xy) -> bool {
        self.open.and_then(|o| o.places).is_some_and(|(list, owner)| !list.contains(p) && !owner.contains(p))
    }
}

impl Gui {
    /// At most one list is open.
    pub fn is_popup_open(&self, id: Id) -> bool {
        self.over.open.is_some_and(|o| o.id == id)
    }
    pub fn any_popup_open(&self) -> bool {
        self.over.open.is_some()
    }
    /// The list has to be shown (`below`) from the next frame on, as long as it is open.
    pub fn toggle_popup(&mut self, id: Id) {
        self.over.open = if self.is_popup_open(id) { None } else { Some(Open { id, places: None, shown: true }) };
        self.request_repaint();
    }
    pub fn close_popup(&mut self) {
        if self.over.open.take().is_some() {
            self.request_repaint();
        }
    }

    /// Lays `add` over the screen, where `place` wants something of its size, but inside the
    /// screen.
    fn float<R>(&mut self, id: Id, layer: Layer, place: impl FnOnce(Xy) -> Xy, add: impl FnOnce(&mut Part) -> R) -> (R, Rect) {
        let (screen, time, frame) = (self.screen, self.time(), self.over.frame);
        let known = self.over.kept.get(&id).copied();
        let since = known.filter(|k| k.frame + 1 >= frame).map_or(time, |k| k.since);
        let size = known.map_or(screen.size(), |k| k.size);
        let ppp = self.pixels_per_point();
        let inside = |v: f32, size: f32, from: f32, to: f32| (v.min(to - size).max(from) * ppp).round() / ppp;
        let at = place(size);
        let at = xy(inside(at.x, size.x, screen.left, screen.right), inside(at.y, size.y, screen.top, screen.bottom));
        let rect = Rect::new(at, size);

        let mut seen = 1.0;
        if known.is_some() {
            // So that the pointer is on it, not on what is behind.
            self.interact(id.with("area"), rect, screen, layer, React::Point, true);
            let part = (time - since) as f32 / self.animation_time;
            if part < 1.0 {
                seen = FIRST + (1.0 - FIRST) * part;
                self.request_repaint();
            }
        }
        // Not cut to its size: its shadow sticks out.
        let mut part = self.part_named(id, layer, rect, screen);
        part.fade(seen);
        if known.is_none() {
            part.only_measure();
        }
        let r = add(&mut part);
        let now = part.used().size();
        if known.is_none() || (now.x - size.x).abs().max((now.y - size.y).abs()) > 0.1 {
            self.request_rebuild();
        }
        self.over.kept.insert(id, Kept { size: now, since, frame });
        (r, Rect::new(at, now))
    }

    fn wants_tooltip(&mut self, r: &Answer, layer: Layer) -> bool {
        if let Some(hand) = r.hand.filter(|_| r.clicked) {
            self.over.known[hand as usize] = Some(r.id);
        }
        if !r.pointed || !r.on {
            return false;
        }
        self.over.has_tooltip.push(r.id);
        let behind = layer < Layer::POPUP && self.any_popup_open();
        let rests = |g: &Self, hand: Hand| !behind && g.is_pointed_at_by(hand, r.id) && !g.lasers[hand as usize].is_used() && g.over.known[hand as usize] != Some(r.id);
        if let Some((id, hand)) = self.over.tip {
            // One at a time.
            let stays = id == r.id && rests(self, hand);
            if id == r.id && !stays {
                self.over.tip = None;
            }
            return stays;
        }
        for hand in Hand::ALL {
            let (time, l) = (self.time(), &self.lasers[hand as usize]);
            let Some(since) = l.pointer.resting_since().filter(|_| rests(self, hand)) else { continue };
            let wait = since.max(l.scrolled_at) + DELAY - time;
            if wait > 0.0 && !self.over.tip_left_at[hand as usize].is_some_and(|t| time - t < GRACE) {
                self.request_repaint_after(wait);
                continue;
            }
            self.over.tip = Some((r.id, hand));
            return true;
        }
        false
    }
}

/// Below `of` if there is space, else above it, right or left of it.
fn beside(of: Rect, size: Xy, screen: Rect) -> Xy {
    let places = [
        of.left_bottom() + xy(0.0, GAP),
        of.left_top() - xy(0.0, GAP + size.y),
        of.right_top() + xy(GAP, 0.0),
        of.left_top() - xy(GAP + size.x, 0.0),
    ];
    let fits = |i: usize, p: Xy| if i < 2 { p.y >= screen.top && p.y + size.y <= screen.bottom } else { p.x >= screen.left && p.x + size.x <= screen.right };
    places.into_iter().enumerate().find(|(i, p)| fits(*i, *p)).map_or(screen.left_top(), |(_, p)| p)
}

impl Part<'_> {
    /// Shows `add` near `r` once the pointer rests on it.
    pub fn tooltip(&mut self, r: &Answer, add: impl FnOnce(&mut Part)) {
        let layer = self.layer();
        if !self.gui.wants_tooltip(r, layer) {
            return;
        }
        let (frame, screen, of) = (self.gui.popup_frame, self.gui.screen, r.rect);
        self.gui.float(r.id.with("tooltip"), Layer::TOOLTIP, |size| beside(of, size, screen), |part| {
            part.block(Kind::Box(&frame, false), |part| {
                part.set_width(TOOLTIP_WIDTH);
                add(part);
            });
        });
    }

    /// The open list `id` (see `Gui::toggle_popup`) right below `owner`, or above it where
    /// more space is; at least as wide. A press beside it closes it, and so does Escape.
    /// `stays`: a click on something in it does not.
    pub fn popup<R>(&mut self, id: Id, owner: &Answer, stays: bool, add: impl FnOnce(&mut Part) -> R) -> Option<R> {
        if !self.gui.is_popup_open(id) {
            return None;
        }
        let clicked = self.gui.clicked_in_front(owner.id);
        let ends = (clicked && !stays) || self.gui.key_pressed(Key::Escape);
        if !owner.rect.overlaps(self.clip()) {
            self.gui.close_popup();
            return None;
        }
        let (frame, screen, of) = (self.gui.popup_frame, self.gui.screen, owner.rect);
        let width = (of.width() - frame.padding.left_top.x - frame.padding.right_bottom.x).max(0.0);
        let place = |size: Xy| {
            let (above, below) = (of.top - screen.top, screen.bottom - of.bottom);
            if size.y <= below || below >= above {
                of.left_bottom()
            } else {
                of.left_top() - xy(0.0, size.y)
            }
        };
        let (r, rect) = self.gui.float(id, Layer::POPUP, place, |part| {
            part.block(Kind::Box(&frame, false), |part| {
                part.set_wide(!part.is_measuring());
                part.reach(width);
                add(part)
            })
        });
        let owner_at = of.intersect(self.clip());
        if let Some(o) = &mut self.gui.over.open {
            (o.places, o.shown) = (Some((rect, owner_at)), true);
        }
        if ends {
            self.gui.close_popup();
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{Button, Event};
    use crate::text::{FixedWidth, Text};

    /// A button at the lower right end of the screen that opens a list of two, a large one
    /// behind all of it, and one with a tooltip.
    struct Screen {
        g: Gui,
        time: f64,
        items: Vec<Rect>,
        clicked: Vec<&'static str>,
        tips: usize,
        wake: Option<f64>,
    }

    const OPENS: Xy = xy(170.0, 90.0);
    const TOLD: Xy = xy(30.0, 90.0);

    impl Screen {
        fn new() -> Self {
            let mut g = Gui::new(Text::shared(FixedWidth));
            g.screen = Rect::new(Xy::ZERO, xy(200.0, 100.0));
            g.popup_frame.padding = crate::Padding::all(6.0);
            let mut s = Self { g, time: 0.0, items: vec![], clicked: vec![], tips: 0, wake: None };
            (0..2).for_each(|_| s.frame(0.1, vec![]));
            s
        }
        fn frame(&mut self, passed: f64, mut events: Vec<Event>) {
            self.time += passed;
            self.clicked.clear();
            let list = Id::new("list");
            loop {
                (self.items, self.tips) = (vec![], 0);
                self.g.begin(self.time, 1.0, std::mem::take(&mut events));
                let screen = self.g.screen;
                let p = &mut self.g.part("t", Layer::MAIN, screen);
                if p.react_as(Id::new("behind"), screen, React::Click).clicked {
                    self.clicked.push("behind");
                }
                let owner = p.react_as(Id::new("owner"), Rect::centred(OPENS, xy(60.0, 20.0)), React::Click);
                if owner.clicked {
                    p.gui.toggle_popup(list);
                }
                let told = p.react_as(Id::new("told"), Rect::centred(TOLD, xy(60.0, 20.0)), React::Click);
                p.tooltip(&told, |p| {
                    self.tips += 1;
                    p.put(xy(50.0, 20.0));
                });
                p.popup(list, &owner, false, |p| {
                    for name in ["one", "two"] {
                        let (rect, r) = p.widget(xy(128.0, 20.0), React::Click);
                        self.items.push(rect);
                        if r.clicked {
                            self.clicked.push(name);
                        }
                    }
                });
                let out = self.g.end();
                self.wake = out.repaint_after;
                if !out.rebuild {
                    break;
                }
            }
        }
        fn click(&mut self, p: Xy) {
            for pressed in [true, false] {
                self.frame(0.02, vec![Event::PointerButton { hand: Hand::MOUSE, pos: p, button: Button::Primary, pressed }]);
            }
        }
    }

    #[test]
    fn a_list_shows_up_at_once_inside_the_screen_and_a_choice_closes_it() {
        let mut s = Screen::new();
        s.click(OPENS);
        assert_eq!(s.items.len(), 2);
        assert!(s.items.iter().all(|r| r.left >= 6.0 && r.right <= 194.0 && r.top >= 6.0 && r.bottom <= 80.0), "{:?}", s.items);
        s.click(s.items[1].middle());
        assert_eq!(s.clicked, ["two"]);
        assert!(!s.g.any_popup_open());
    }

    #[test]
    fn a_press_beside_a_list_only_closes_it() {
        let mut s = Screen::new();
        s.click(OPENS);
        s.click(xy(20.0, 20.0));
        assert!(!s.g.any_popup_open() && s.clicked.is_empty());
        s.click(xy(20.0, 20.0));
        assert_eq!(s.clicked, ["behind"]);
        s.click(OPENS);
        s.click(OPENS);
        assert!(!s.g.any_popup_open(), "its button closes it too");
        s.click(OPENS);
        s.frame(0.02, vec![Event::Key { key: Key::Escape, pressed: true, modifiers: Default::default() }]);
        assert!(!s.g.any_popup_open());
    }

    #[test]
    fn either_hand_closes_a_list_and_presses_nothing_else() {
        let mut s = Screen::new();
        let left = |p: Xy, pressed| vec![Event::PointerButton { hand: Hand::Left, pos: p, button: Button::Primary, pressed }];
        let behind = xy(20.0, 20.0);
        // Pressed before the other hand opens a list: letting go of it leaves the list open.
        s.frame(0.02, left(behind, true));
        s.click(OPENS);
        s.frame(0.02, left(behind, false));
        assert!(s.g.any_popup_open() && s.clicked == ["behind"]);
        s.frame(0.02, left(behind, true));
        s.frame(0.02, left(behind, false));
        assert!(!s.g.any_popup_open() && s.clicked.is_empty());
        s.click(OPENS);
        let one = s.items[0].middle();
        s.frame(0.02, left(one, true));
        s.frame(0.02, left(one, false));
        assert!(!s.g.any_popup_open() && s.clicked == ["one"]);
    }

    #[test]
    fn a_tooltip_belongs_to_the_hand_that_rests() {
        let mut s = Screen::new();
        let left = |p: Xy| vec![Event::PointerMoved(Hand::Left, p)];
        s.frame(0.02, left(TOLD));
        // The other hand is busy elsewhere.
        for i in 0..60 {
            s.frame(0.011, vec![Event::PointerMoved(Hand::MOUSE, xy(20.0 + 2.5 * i as f32, 20.0))]);
        }
        assert!(s.tips > 0);
        s.click(xy(150.0, 20.0));
        assert!(s.tips > 0, "what the other clicks does not take it away");
        // The other comes, the one that rested goes: a new rest is needed.
        s.frame(1.0, vec![]);
        s.frame(0.3, vec![Event::PointerMoved(Hand::MOUSE, TOLD), Event::PointerMoved(Hand::Left, xy(100.0, 20.0))]);
        assert_eq!(s.tips, 0);
        s.frame(0.6, vec![]);
        assert!(s.tips > 0);
    }

    /// The first hand has clicked it, so it is told nothing and nothing waits. Another one that
    /// comes there has to be told, though the widget looks the same.
    #[test]
    fn a_hand_that_joins_another_gets_its_tooltip() {
        let mut s = Screen::new();
        s.click(TOLD);
        s.frame(0.02, vec![]);
        s.frame(0.02, vec![]);
        assert_eq!((s.tips, s.wake), (0, None));
        assert!(!s.g.only_moves(s.time + 0.01, &[Event::PointerMoved(Hand::Left, TOLD)]));
        s.frame(0.02, vec![Event::PointerMoved(Hand::Left, TOLD)]);
        assert!(s.wake.is_some_and(|w| w > 0.0 && w <= DELAY));
        s.frame(0.6, vec![]);
        assert!(s.tips > 0);
    }

    #[test]
    fn a_list_whose_owner_is_gone_is_closed() {
        let mut s = Screen::new();
        s.click(OPENS);
        s.g.begin(9.0, 1.0, vec![]);
        s.g.end();
        assert!(!s.g.any_popup_open());
    }

    #[test]
    fn a_tooltip_comes_to_a_trembling_hand() {
        let mut s = Screen::new();
        let near = |i: i32| vec![Event::PointerMoved(Hand::MOUSE, TOLD + xy(4.0 * (i as f32).sin(), 3.0 * (i as f32).cos()))];
        let mut came = None;
        for i in 0..80 {
            s.frame(0.011, near(i));
            assert!(s.tips > 0 || (s.wake.is_some_and(|w| w <= DELAY) && came.is_none()), "stays once it is there");
            came = came.or((s.tips > 0).then_some(s.time));
        }
        assert!(came.is_some_and(|t| (t - 0.2 - DELAY).abs() < 0.03), "{came:?}");
        // Clicked, it is known, until the pointer comes back.
        s.click(TOLD);
        s.frame(1.0, near(0));
        assert_eq!((s.tips, s.clicked.len()), (0, 0));
        s.frame(0.1, vec![Event::PointerMoved(Hand::MOUSE, xy(100.0, 20.0))]);
        s.frame(0.1, near(0));
        assert_eq!(s.tips, 0);
        s.frame(0.6, vec![]);
        assert!(s.tips > 0);
    }
}
