//! What the two pointers do to the widgets: which each is aimed at, and what it holds.
//!
//! Neither changes what the other does. But a widget has one holder, and a list is scrolled by
//! one of them at a time: a press of the other on it does nothing.
//!
//! A screen is told where the widgets were in the frame before. So the pointers are aimed once
//! more at the places that came out, and if that gives the screen another answer than the one
//! it was built with, it is built again before anybody sees it. A widget looks the same whether
//! one of them points at it or both, so that is no other answer.

use crate::geom::Xy;
use crate::gui::{Gui, Id, Scroller, Watched, TURN};
use crate::hit::{Hits, Widget};
use crate::input::{Act, Event, Hand, Key, Pointer};

/// One pointer and what it does.
pub(crate) struct Laser {
    pub pointer: Pointer,
    pub aim: Aim,
    held: Option<Held>,
    // In this frame:
    clicked: Vec<Id>,
    drag_started: Option<Id>,
    drag_stopped: Option<Id>,
    cancelled: Option<Id>,
    /// It pressed, and not where the other one is at work.
    pressed: bool,
    /// What its stick or wheel turns, and by how much.
    turn: Option<(Id, f32, f32)>,
    // Later:
    /// Told in the next build.
    cancelled_late: Option<Id>,
    /// What it turned last, and when.
    turned: Option<(Id, f64)>,
    pub scrolled_at: f64,
}

impl Default for Laser {
    fn default() -> Self {
        Self {
            pointer: Pointer::default(),
            aim: Aim::default(),
            held: None,
            clicked: Vec::new(),
            drag_started: None,
            drag_stopped: None,
            cancelled: None,
            pressed: false,
            turn: None,
            cancelled_late: None,
            turned: None,
            scrolled_at: f64::NEG_INFINITY,
        }
    }
}

impl Laser {
    fn dragged(&self) -> Option<Id> {
        self.held.filter(|h| h.dragging).and_then(|h| h.drag)
    }
    /// It drags it, or would click it.
    fn holds(&self, id: Id) -> bool {
        self.held.is_some_and(|h| h.click == Some(id)) || self.dragged() == Some(id)
    }
    /// It holds something.
    pub fn is_used(&self) -> bool {
        self.held.is_some_and(|h| h.click.or(h.drag).is_some())
    }
    /// It does nothing but point.
    pub fn is_quiet(&self, time: f64) -> bool {
        self.held.is_none() && self.scrolled_at < time
    }
    fn points_at(&self, id: Id) -> bool {
        self.aim.hovered.contains(&id)
    }
    /// Cancels what is held. There is one cancellation slot per pointer
    /// per frame: if two holds end this way in one frame, only the first
    /// is told (the second hold is still dropped).
    fn cancel(&mut self) {
        self.cancelled = self.held.take().and_then(|h| h.click.or(h.drag)).or(self.cancelled);
    }
}

/// What a pointer is aimed at.
#[derive(Default)]
pub(crate) struct Aim {
    /// As the screen was told, and where the pointer was then. Nowhere known: widgets have
    /// moved since.
    hits: Hits,
    told_at: Option<Option<Xy>>,
    /// The reach `hits` was aimed with: the same place aims otherwise at another reach.
    told_reach: f32,
    /// What shows that it is pointed at.
    pub hovered: Vec<Id>,
    /// What the screen will be told next, as far as that is known. Kept only to save searches
    /// and memory.
    next: Hits,
    next_at: Option<Option<Xy>>,
    next_reach: f32,
    next_hovered: Vec<Id>,
    #[cfg(test)]
    pub searches: usize,
}

impl Aim {
    /// Finds what is at `p`, unless that is known.
    fn look(&mut self, widgets: &[Widget], p: Option<Xy>, reach: f32) {
        if self.told_at == Some(p) && self.told_reach.to_bits() == reach.to_bits() {
            self.next_at = None;
        } else if self.next_at != Some(p) || self.next_reach.to_bits() != reach.to_bits() {
            #[cfg(test)]
            {
                self.searches += usize::from(p.is_some());
            }
            // What it is aimed at stays so while it trembles.
            self.next.aim(widgets, p, self.hits.click.or(self.hits.drag), reach);
            self.next_at = Some(p);
            self.next_reach = reach;
        }
    }
    /// After `look`.
    fn coming(&self) -> &Hits {
        if self.next_at.is_some() {
            &self.next
        } else {
            &self.hits
        }
    }
    fn come(&mut self) {
        if let Some(p) = self.next_at.take() {
            std::mem::swap(&mut self.hits, &mut self.next);
            self.told_at = Some(p);
            self.told_reach = self.next_reach;
        }
    }
    fn forget_places(&mut self) {
        (self.told_at, self.next_at) = (None, None);
    }
}

/// What the button went down on.
#[derive(Clone, Copy, Debug, Default)]
struct Held {
    click: Option<Id>,
    drag: Option<Id>,
    /// It is a drag now, no longer a click.
    dragging: bool,
    new: bool,
}

/// What shows that it is pointed at, for a pointer that is aimed at `hits`.
fn lit(held: Option<&Held>, strayed: bool, hits: &Hits, out: &mut Vec<Id>) {
    out.clear();
    match held {
        // Nothing else is lit meanwhile, and what is held only as long as a click would count.
        Some(h) if h.dragging => out.extend(h.drag),
        Some(h) => out.extend(h.click.filter(|id| !strayed || hits.contains.contains(id))),
        None => out.extend_from_slice(&hits.hovered),
    }
}

/// What the pointers do to one widget, for the answer of `Gui::interact`.
#[derive(Default)]
pub(crate) struct Doings {
    /// Who does it, else who points at it.
    pub hand: Option<Hand>,
    pub contains: bool,
    pub hovered: bool,
    pub pressed: bool,
    pub clicked: bool,
    pub dragged: bool,
    pub drag_started: bool,
    pub drag_stopped: bool,
    pub cancelled: bool,
}

/// Aiming.
impl Gui {
    pub(crate) fn places(&self) -> [Option<Xy>; 2] {
        [0, 1].map(|i| self.lasers[i].pointer.pos())
    }
    /// Aims at `places`, where the widgets are now.
    pub(crate) fn look(&mut self, places: [Option<Xy>; 2]) {
        for (l, p) in self.lasers.iter_mut().zip(places) {
            l.aim.look(&self.before, p, self.reach);
        }
    }
    /// The widgets are elsewhere now.
    pub(crate) fn look_anew(&mut self) {
        self.lasers.iter_mut().for_each(|l| l.aim.forget_places());
        self.look(self.places());
    }

    /// After `look`: all the last build asked about the pointers still has the same answer.
    pub(crate) fn points_as_before(&mut self, places: [Option<Xy>; 2]) -> bool {
        for l in &mut self.lasers {
            let mut hovered = std::mem::take(&mut l.aim.next_hovered);
            lit(l.held.as_ref(), l.pointer.strayed(), l.aim.coming(), &mut hovered);
            l.aim.next_hovered = hovered;
        }
        let [a, b] = [0, 1].map(|i| &self.lasers[i].aim);
        // A widget that is no longer there asks nothing.
        let there = |id: &Id| self.before.iter().any(|w| w.id == *id);
        let same = |now: [&[Id]; 2], told: [&[Id]; 2]| {
            let either = |v: &[&[Id]; 2], id: &Id| v[0].contains(id) || v[1].contains(id);
            now.iter().copied().flatten().all(|id| either(&told, id)) && told.iter().copied().flatten().all(|id| either(&now, id) || !there(id))
        };
        // A tooltip waits for one of them, not for either.
        let same_hand = |id: &Id| [a, b].iter().all(|a| a.next_hovered.contains(id) == a.hovered.contains(id));
        let as_told = |w: &Watched| self.is_inside(w.rect, w.layer, places) == w.inside;
        same([&a.coming().contains, &b.coming().contains], [&a.hits.contains, &b.hits.contains])
            && same([&a.next_hovered, &b.next_hovered], [&a.hovered, &b.hovered])
            && self.over.has_tooltip.iter().all(same_hand)
            && self.watched.borrow().iter().all(as_told)
    }
    /// If so, that is what they are aimed at from now on.
    pub(crate) fn keep_answers(&mut self) {
        for Laser { aim, .. } in &mut self.lasers {
            aim.come();
            std::mem::swap(&mut aim.hovered, &mut aim.next_hovered);
        }
    }
}

/// Pressing, dragging, scrolling.
impl Gui {
    /// Tells the pointers what they do in this frame. The presses of both stay in order.
    pub(crate) fn move_pointers(&mut self, time: f64, events: &[Event]) {
        self.acts.clear();
        self.lasers.iter_mut().for_each(|l| l.pointer.begin(time));
        for e in events {
            let Some(hand) = e.hand() else { continue };
            let act = self.lasers[hand as usize].pointer.take(e);
            self.acts.extend(act.map(|a| (hand, a)));
        }
        self.lasers.iter_mut().for_each(|l| l.pointer.finish());
    }

    /// Finds what the sticks and the wheel turn: the innermost list under the pointer that can
    /// still move that way. It keeps them until a pause, so that the page does not run off
    /// when the list on it is at its end, and no list that comes along stops the page.
    pub(crate) fn turn_wheels(&mut self) {
        for hand in Hand::ALL {
            let (time, i) = (self.time(), hand as usize);
            self.lasers[i].turn = None;
            let (mut stick, mut notches) = (Xy::ZERO, Xy::ZERO);
            for e in self.events().iter().filter(|e| e.hand() == Some(hand)) {
                match e {
                    Event::Scroll(_, v) => stick += *v,
                    Event::Notch(v) => notches += *v,
                    _ => {}
                }
            }
            if stick + notches == Xy::ZERO {
                continue;
            }
            self.lasers[i].scrolled_at = time;
            let l = &self.lasers[i];
            let on = |v: Xy, axis: usize| [v.x, v.y][axis];
            let last = l.turned.filter(|(_, then)| time - then < TURN).map(|(id, _)| id);
            let found = self.scrollers.iter().filter(|s| self.is_inside(s.rect, Some(s.layer), [l.pointer.pos(), None])).find(|s| {
                let by = on(stick + notches, s.axis);
                by != 0.0 && last.map_or(if by > 0.0 { s.can.0 } else { s.can.1 }, |id| id == s.id)
            });
            if let Some(&Scroller { id, axis, .. }) = found.filter(|s| !self.is_scrolling(hand.other(), s.id)) {
                let l = &mut self.lasers[i];
                l.turn = Some((id, on(stick, axis), on(notches, axis)));
                l.turned = Some((id, time));
            }
        }
    }
    /// Something at `at` can be scrolled up or down, as the screen was last built.
    pub fn can_scroll_at(&self, at: Xy) -> bool {
        let at = [Some(at), None];
        self.scrollers.iter().any(|s| s.axis == 1 && (s.can.0 || s.can.1) && self.is_inside(s.rect, Some(s.layer), at))
    }
    /// How far it is scrolled in this frame, by the stick and by the wheel.
    pub(crate) fn turned(&self, id: Id) -> (f32, f32) {
        self.lasers.iter().find_map(|l| l.turn.filter(|t| t.0 == id)).map_or((0.0, 0.0), |(_, stick, notches)| (stick, notches))
    }
    /// The list that is moved by dragging `id`; `id` itself if it is none.
    fn list_of(&self, id: Id) -> Id {
        self.scrollers.iter().find(|s| s.page == id || s.bar == id).map_or(id, |s| s.id)
    }
    /// `hand` moves the list that belongs to `id`.
    fn is_scrolling(&self, hand: Hand, id: Id) -> bool {
        let (l, id) = (&self.lasers[hand as usize], self.list_of(id));
        let turned = l.turned.is_some_and(|(list, then)| list == id && self.time() - then < TURN);
        turned || l.dragged().is_some_and(|d| self.list_of(d) == id)
    }

    /// Clicks and drags. A press goes to what it is aimed at when it happens, however far the
    /// laser jumps in the same frame. What only can be dragged follows at once; where a click
    /// is possible, a drag begins when the pointer leaves the spot.
    pub(crate) fn follow_pointers(&mut self) {
        for l in &mut self.lasers {
            (l.drag_started, l.drag_stopped, l.pressed) = (None, None, false);
            l.cancelled = l.cancelled_late.take();
            l.clicked.clear();
            if let Some(h) = &mut l.held {
                h.new = false;
            }
        }
        for n in 0..self.acts.len() {
            let (hand, act) = self.acts[n];
            match act {
                Act::Pressed(p) => self.press(hand, p),
                Act::Released { at, strayed } => self.release(hand, at, strayed),
                Act::Cancelled => self.lasers[hand as usize].cancel(),
            }
        }
        if self.events().iter().any(|e| matches!(e, Event::Key { key: Key::Escape, pressed: true, .. })) {
            self.lasers.iter_mut().for_each(Laser::cancel);
        }
        for hand in Hand::ALL {
            self.begin_drag(hand);
            let Laser { pointer, aim, held, .. } = &mut self.lasers[hand as usize];
            aim.come();
            lit(held.as_ref(), pointer.strayed(), &aim.hits, &mut aim.hovered);
        }
    }
    fn press(&mut self, hand: Hand, p: Xy) {
        // A second press without a release (device reconnect, a lost
        // release event): the old hold is cancelled first, never silently
        // overwritten, so its widget hears about the end.
        if self.lasers[hand as usize].held.is_some() {
            self.lasers[hand as usize].cancel();
        }
        // It holds nothing if that is not for it.
        let (mut held, mut pressed) = (Held::default(), true);
        if self.over.is_beside(p) {
            self.close_popup();
        } else {
            let (click, drag) = self.aimed_at(hand, p);
            let dragging = click.is_none() && drag.is_some();
            let other = hand.other();
            let taken = |id: Id| self.lasers[other as usize].holds(id) || (dragging && self.is_scrolling(other, id));
            pressed = !click.or(drag).is_some_and(taken);
            if pressed {
                held = Held { click, drag, dragging, new: true };
            }
        }
        let l = &mut self.lasers[hand as usize];
        l.drag_started = held.drag.filter(|_| held.dragging);
        (l.held, l.pressed) = (Some(held), pressed);
    }
    /// Lets go. A press that strayed does not click, even if it is let go
    /// back over the widget, when the widget could also be dragged
    /// (drag.is_some()): straying turned it into a drag attempt. A
    /// click-only widget still clicks if let go over itself.
    fn release(&mut self, hand: Hand, at: Xy, strayed: bool) {
        let l = &mut self.lasers[hand as usize];
        let Some(h) = l.held.take() else { return };
        let still_on = |id: &Id| !strayed || (h.drag.is_none() && self.before.iter().any(|w| w.id == *id && w.rect.contains(at)));
        if h.dragging {
            l.drag_stopped = h.drag;
        } else {
            l.clicked.extend(h.click.filter(still_on));
        }
    }
    /// A press that strayed drags, as soon as the other hand does not.
    fn begin_drag(&mut self, hand: Hand) {
        let l = &self.lasers[hand as usize];
        let Some(id) = l.held.filter(|h| l.pointer.strayed() && !h.dragging).and_then(|h| h.drag) else { return };
        if self.is_scrolling(hand.other(), id) {
            return;
        }
        let l = &mut self.lasers[hand as usize];
        l.drag_started = Some(id);
        if let Some(h) = &mut l.held {
            (h.dragging, h.click) = (true, None);
        }
    }
    pub(crate) fn is_dragged_on(&self) -> bool {
        self.lasers.iter().any(|l| l.dragged().is_some() && l.pointer.delta() != Xy::ZERO)
    }
    /// Something dragged is not where it was among `then`.
    pub(crate) fn has_drag_moved(&self, then: &[Widget]) -> bool {
        let place = |widgets: &[Widget], id: Id| widgets.iter().find(|w| w.id == id).map(|w| w.rect);
        self.lasers.iter().filter_map(Laser::dragged).any(|id| place(then, id) != place(&self.before, id))
    }
    /// What a press at `p` would click and drag.
    fn aimed_at(&self, hand: Hand, p: Xy) -> (Option<Id>, Option<Id>) {
        let Laser { pointer, aim, .. } = &self.lasers[hand as usize];
        if pointer.pos() == Some(p) {
            return (aim.coming().click, aim.coming().drag);
        }
        let mut hits = Hits::default();
        hits.aim(&self.before, Some(p), aim.hits.click.or(aim.hits.drag), self.reach);
        (hits.click, hits.drag)
    }
    /// The press on what the last build left out or disabled is cancelled, and nothing that took
    /// its place is held until the next press. Judged per sense: a widget
    /// that stops dragging mid-drag cancels the drag, one that stops
    /// clicking drops only the click (a drag it still allows may still
    /// begin), and vice versa.
    pub(crate) fn drop_what_is_gone(&mut self) {
        let click_gone = |id: &Id| !self.before.iter().any(|w| w.id == *id && w.sense.clicks());
        let drag_gone = |id: &Id| !self.before.iter().any(|w| w.id == *id && w.sense.drags());
        for l in &mut self.lasers {
            let Some(mut h) = l.held else { continue };
            if h.dragging {
                if let Some(id) = h.drag.filter(drag_gone) {
                    l.held = Some(Held::default());
                    l.cancelled_late = Some(id);
                }
                continue;
            }
            let click_lost = h.click.filter(click_gone);
            let drag_lost = h.drag.filter(drag_gone);
            match (click_lost, drag_lost) {
                (Some(id), Some(_)) => {
                    // Nothing of the press is left.
                    l.held = Some(Held::default());
                    l.cancelled_late = Some(id);
                }
                (Some(id), None) if h.drag.is_none() => {
                    l.held = Some(Held::default());
                    l.cancelled_late = Some(id);
                }
                (Some(id), None) => {
                    // The click is gone but the drag may still begin.
                    h.click = None;
                    l.held = Some(h);
                    l.cancelled_late = Some(id);
                }
                (None, Some(id)) if h.click.is_none() => {
                    // The click went earlier and now the drag too:
                    // nothing of the press is left.
                    l.held = Some(Held::default());
                    l.cancelled_late = Some(id);
                }
                (None, Some(_)) => {
                    // Only the drag is gone; the click may still land.
                    h.drag = None;
                    l.held = Some(h);
                }
                (None, None) => {}
            }
        }
    }
}

/// Asking.
impl Gui {
    pub(crate) fn doings(&self, id: Id) -> Doings {
        let (mut d, mut most) = (Doings::default(), 0);
        for (l, hand) in self.lasers.iter().zip(Hand::ALL) {
            let is = |other: Option<Id>| other == Some(id);
            let (hovered, clicked, dragged) = (l.points_at(id), l.clicked.contains(&id), is(l.dragged()));
            let does = match () {
                _ if l.holds(id) => 4,
                _ if clicked || is(l.drag_stopped) => 3,
                _ if is(l.cancelled) => 2,
                _ => u8::from(hovered),
            };
            if does > most {
                (most, d.hand) = (does, Some(hand));
            }
            d.contains |= l.aim.hits.contains.contains(&id);
            d.hovered |= hovered;
            d.pressed |= dragged || (l.holds(id) && hovered);
            d.clicked |= clicked;
            d.dragged |= dragged;
            d.drag_started |= is(l.drag_started);
            d.drag_stopped |= is(l.drag_stopped);
            d.cancelled |= is(l.cancelled);
        }
        d
    }
    pub(crate) fn is_pointed_at_by(&self, hand: Hand, id: Id) -> bool {
        self.lasers[hand as usize].points_at(id)
    }
    /// A press of this frame went to something else. A press on empty
    /// ground (or beside a popup) counts as beside every widget: it is a
    /// press that went to nothing in particular, which is what callers
    /// closing things on an outside press want.
    pub(crate) fn is_pressed_beside(&self, id: Id) -> bool {
        self.lasers.iter().any(|l| l.pressed && !l.points_at(id))
    }
    pub(crate) fn has_pressed(&self, hand: Hand) -> bool {
        self.lasers[hand as usize].pressed
    }
    /// It would be dragged by a press of this frame.
    pub(crate) fn is_newly_held(&self, id: Id) -> bool {
        self.lasers.iter().any(|l| l.held.is_some_and(|h| h.new && h.drag == Some(id)))
    }
    /// The presses of this frame that would drag `id` are not to be clicks.
    pub(crate) fn forbid_click(&mut self, id: Id) {
        for h in self.lasers.iter_mut().filter_map(|l| l.held.as_mut()).filter(|h| h.new && h.drag == Some(id)) {
            h.click = None;
        }
    }
    /// Where something is dragged to, also before it is placed in this frame.
    pub(crate) fn dragged_to(&self, id: Id) -> Option<Xy> {
        self.lasers.iter().find(|l| l.dragged() == Some(id) || l.drag_stopped == Some(id))?.pointer.acted_at()
    }
    /// Something on an open list was clicked in this frame, other than `but`. (One hand may let
    /// go of what it pressed behind the list before the other one opened that.)
    pub(crate) fn clicked_in_front(&self, but: Id) -> bool {
        let in_front = |id: &Id| *id != but && self.before.iter().any(|w| w.id == *id && w.layer > crate::gui::Layer::MAIN);
        self.lasers.iter().flat_map(|l| &l.clicked).any(in_front)
    }
    pub(crate) fn held(&self) -> [Option<Id>; 4] {
        let [a, b] = [0, 1].map(|i| self.lasers[i].held.unwrap_or_default());
        [a.click, a.drag, b.click, b.drag]
    }
    /// Some widget is held down or dragged.
    pub fn is_using_pointer(&self) -> bool {
        self.lasers.iter().any(Laser::is_used)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{xy, Rect};
    use crate::answer::{Answer, React};
    use crate::gui::{Layer, Output};
    use crate::input::Button;
    use crate::text::{FixedWidth, Text};

    fn button(pos: Xy, pressed: bool) -> Event {
        Event::PointerButton { hand: Hand::MOUSE, pos, button: Button::Primary, pressed }
    }
    /// From afar a press may stray further, from close by never less than usual.
    #[test]
    fn a_press_may_stray_as_far_as_allowed() {
        for (allowed, by, clicks) in [(0.0, 27.0, true), (0.0, 29.0, false), (80.0, 79.0, true), (80.0, 81.0, false)] {
            let mut p = Pointer::default();
            p.allow(allowed);
            let acts = [button(xy(10.0, 10.0), true), moved(10.0 + by, 10.0), button(xy(10.0 + by, 10.0), false)].map(|e| p.take(&e));
            assert_eq!(acts[2], Some(Act::Released { at: xy(10.0 + by, 10.0), strayed: !clicks }), "{allowed} {by}");
        }
    }
    fn moved(x: f32, y: f32) -> Event {
        Event::PointerMoved(Hand::MOUSE, xy(x, y))
    }
    /// A row of the page, 100 wide and 30 high, `y` from the top.
    fn row(name: u32, y: f32) -> (u32, Rect, React) {
        (name, Rect::new(xy(0.0, y), xy(100.0, 30.0)), React::Click)
    }

    struct Screen {
        g: Gui,
        time: f64,
        /// How often it was built in the last frame.
        runs: usize,
        out: Output,
    }

    impl Screen {
        fn new() -> Self {
            Self { g: Gui::new(Text::shared(FixedWidth)), time: 0.0, runs: 0, out: Output { repaint_after: None, rebuild: false } }
        }
        /// `widgets` gets the number of the run, from 0, and what happened in the run before.
        /// Returns what happened in all runs.
        fn frame(&mut self, mut events: Vec<Event>, mut widgets: impl FnMut(usize, &[Answer]) -> Vec<(u32, Rect, React)>) -> Vec<Vec<Answer>> {
            self.time += 0.01;
            let mut all: Vec<Vec<Answer>> = Vec::new();
            loop {
                let list = widgets(all.len(), all.last().map_or(&[], |r| r));
                self.g.begin(self.time, 1.0, std::mem::take(&mut events));
                all.push(list.iter().map(|(name, rect, sense)| self.g.interact(Id::new(name), *rect, Rect::ALL, Layer::MAIN, *sense, true)).collect());
                self.out = self.g.end();
                self.runs = all.len();
                if !self.out.rebuild {
                    return all;
                }
            }
        }
    }

    #[test]
    fn what_moved_under_the_pointer_is_lit_before_anyone_sees_the_frame() {
        let mut s = Screen::new();
        s.frame(vec![moved(50.0, 15.0)], |_, _| vec![row(1, 0.0), row(2, 40.0)]);
        // The page has moved up.
        let r = s.frame(vec![], |_, _| vec![row(1, -40.0), row(2, 0.0)]);
        assert_eq!((r.len(), r[1][0].pointed, r[1][1].pointed), (2, false, true));
        assert_eq!(s.out.repaint_after, None, "and no frame after that");
        // A little: the same row is under it.
        s.frame(vec![], |_, _| vec![row(1, -35.0), row(2, 5.0)]);
        assert_eq!((s.runs, s.out.repaint_after), (1, None));
        // One comes that nothing points at, another goes that was pointed at.
        s.frame(vec![], |_, _| vec![row(2, 5.0), row(3, 90.0)]);
        assert_eq!((s.runs, s.out.repaint_after), (1, None));
        s.frame(vec![], |_, _| vec![row(3, 90.0)]);
        assert_eq!((s.runs, s.out.repaint_after), (1, None));
    }

    #[test]
    fn beside_it_counts_only_while_the_reach_says_so() {
        let mut s = Screen::new();
        // Beside the row, within reach: it is meant.
        let r = s.frame(vec![moved(105.0, 15.0)], |_, _| vec![row(1, 0.0)]);
        assert!(r.last().unwrap()[0].pointed);
        // The reach goes away under a pointer that does not move.
        s.g.reach = 0.0;
        let r = s.frame(vec![], |_, _| vec![row(1, 0.0)]);
        assert!(!r.last().unwrap()[0].pointed);
        s.g.reach = crate::hit::REACH;
        let r = s.frame(vec![], |_, _| vec![row(1, 0.0)]);
        assert!(r.last().unwrap()[0].pointed);
    }

    #[test]
    fn a_pending_look_also_follows_the_reach() {
        // Two looks without the answer being told in between (only_moves
        // saying no, then begin): the second reach wins, the same reach
        // searches no more.
        let widgets = [Widget { id: Id::new(1_u32), layer: Layer::MAIN, rect: Rect::new(xy(0.0, 0.0), xy(100.0, 30.0)), sense: React::Click, dead: false }];
        let mut aim = Aim::default();
        aim.look(&widgets, Some(xy(105.0, 15.0)), crate::hit::REACH);
        assert_eq!(aim.coming().click, Some(Id::new(1_u32)));
        aim.look(&widgets, Some(xy(105.0, 15.0)), 0.0);
        assert_eq!(aim.coming().click, None);
        let searches = aim.searches;
        aim.look(&widgets, Some(xy(105.0, 15.0)), 0.0);
        assert_eq!(aim.searches, searches, "same place, same reach: no new search");
    }

    #[test]
    fn a_click_counts_in_the_first_run_only() {
        let mut s = Screen::new();
        let p = xy(50.0, 15.0);
        s.frame(vec![button(p, true)], |_, _| vec![row(1, 0.0)]);
        s.frame(vec![button(p, true)], |_, _| vec![row(1, 0.0)]);
        // The click puts another row there.
        let mut clicks = 0;
        let r = s.frame(vec![button(p, false)], |run, before| {
            clicks += before.iter().filter(|r| r.clicked).count();
            if run == 0 { vec![row(1, 0.0)] } else { vec![row(2, 0.0), row(1, 40.0)] }
        });
        assert!(r[0][0].clicked && r.len() == 1);
        let r = s.frame(vec![], |_, _| vec![row(2, 0.0), row(1, 40.0)]);
        assert!(r.len() == 2 && r.iter().flatten().all(|r| !r.clicked) && r[1][0].pointed);
        assert_eq!(clicks, 0);
        // Pressed while the rows move: built twice, clicked once.
        s.frame(vec![button(p, true)], |_, _| vec![row(2, 0.0)]);
        let r = s.frame(vec![button(p, false)], |_, _| vec![row(2, 200.0), row(3, 0.0)]);
        assert_eq!(r.iter().map(|r| r.iter().filter(|r| r.clicked).count()).collect::<Vec<_>>(), [1, 0]);
        assert_eq!(s.out.repaint_after, Some(0.0), "the app may do something about it");
    }

    #[test]
    fn what_is_held_keeps_the_aim_and_what_takes_its_place_gets_nothing() {
        let mut s = Screen::new();
        let p = xy(50.0, 15.0);
        s.frame(vec![moved(50.0, 15.0)], |_, _| vec![row(1, 0.0)]);
        s.frame(vec![button(p, true)], |_, _| vec![row(1, 0.0)]);
        let r = s.frame(vec![], |_, _| vec![row(1, 40.0), row(2, 0.0)]);
        let last = r.last().unwrap();
        assert!(last[0].held && !last[1].pointed && !last[1].held);
        // Now it goes.
        let r = s.frame(vec![], |_, _| vec![row(2, 0.0)]);
        assert!(!r.last().unwrap()[0].held && !s.g.is_using_pointer());
        let r = s.frame(vec![button(p, false)], |_, _| vec![row(2, 0.0)]);
        assert!(r.iter().flatten().all(|r| !r.clicked));
        s.frame(vec![button(p, true)], |_, _| vec![row(2, 0.0)]);
        let r = s.frame(vec![button(p, false)], |_, _| vec![row(2, 0.0)]);
        assert!(r[0][0].clicked, "the next press is one");
        // Gone in the very frame of the press.
        s.frame(vec![button(p, true)], |_, _| vec![row(3, 0.0)]);
        assert!(!s.g.is_using_pointer());
    }

    #[test]
    fn a_cancelled_press_clicks_nothing_and_is_told_once() {
        let p = xy(50.0, 15.0);
        let rows = |_: usize, _: &[Answer]| vec![row(1, 0.0), row(2, 40.0)];
        for end in [Event::PointerCancelled(Hand::MOUSE), Event::PointerGone(Hand::MOUSE)] {
            let mut s = Screen::new();
            s.frame(vec![], rows);
            s.frame(vec![button(p, true)], rows);
            let r = s.frame(vec![end.clone(), end, button(p, false)], rows);
            assert!(r.len() == 1 && r[0][0].cancelled && !r[0][0].clicked && !r[0][0].held);
            assert!(!s.frame(vec![button(p, false)], rows)[0][0].cancelled);
            s.frame(vec![button(p, true)], rows);
            assert!(s.frame(vec![button(p, false)], rows)[0][0].clicked);
        }
    }

    #[test]
    fn what_is_disabled_while_held_is_told_once() {
        let mut s = Screen::new();
        let p = xy(50.0, 15.0);
        let mut show = |events, enabled| {
            s.time += 0.01;
            s.g.begin(s.time, 1.0, events);
            let r = s.g.interact(Id::new(1), row(1, 0.0).1, Rect::ALL, Layer::MAIN, React::Click, enabled);
            s.g.end();
            [r.held, r.clicked, r.cancelled]
        };
        show(vec![], true);
        assert_eq!(show(vec![button(p, true)], true), [true, false, false]);
        assert_eq!(show(vec![], false), [false; 3]);
        assert_eq!(show(vec![], true), [false, false, true]);
        assert_eq!(show(vec![button(p, false)], true), [false; 3]);
    }

    #[test]
    fn losing_one_sense_drops_only_that_hold() {
        let p = xy(50.0, 15.0);
        // Both -> Drag while held: the click is dropped, release clicks nothing.
        let mut s = Screen::new();
        let both = |_: usize, _: &[Answer]| vec![(1, row(1, 0.0).1, React::Both)];
        s.frame(vec![], both);
        s.frame(vec![button(p, true)], both);
        s.frame(vec![], |_, _| vec![(1, row(1, 0.0).1, React::Drag)]);
        let r = s.frame(vec![button(p, false)], |_, _| vec![(1, row(1, 0.0).1, React::Drag)]);
        assert!(r.iter().flatten().all(|r| !r.clicked), "no click after the click sense went");
        // Both -> Click after the drag began: the drag is cancelled.
        let mut s = Screen::new();
        s.frame(vec![], both);
        s.frame(vec![button(p, true)], both);
        let r = s.frame(vec![moved(50.0, 90.0)], both);
        assert!(r.last().unwrap()[0].drag.on, "dragging: {r:?}");
        let r = s.frame(vec![moved(50.0, 95.0)], |_, _| vec![(1, row(1, 0.0).1, React::Click)]);
        assert!(r.iter().flatten().any(|r| r.cancelled), "drag cancelled: {r:?}");
        assert!(!s.g.is_using_pointer());
        let r = s.frame(vec![moved(50.0, 100.0)], |_, _| vec![(1, row(1, 0.0).1, React::Click)]);
        assert!(r.iter().flatten().all(|r| !r.cancelled), "told once: {r:?}");
        // Both -> Drag -> Click before the drag began: the click went
        // first, then the drag; nothing is left and it is cancelled,
        // not held as an empty press.
        let mut s = Screen::new();
        s.frame(vec![], both);
        s.frame(vec![button(p, true)], both);
        s.frame(vec![], |_, _| vec![(1, row(1, 0.0).1, React::Drag)]);
        let r = s.frame(vec![], |_, _| vec![(1, row(1, 0.0).1, React::Click)]);
        let r2 = s.frame(vec![], |_, _| vec![(1, row(1, 0.0).1, React::Click)]);
        assert!(r.iter().chain(&r2).flatten().any(|r| r.cancelled), "cancelled: {r:?} {r2:?}");
        assert!(!s.g.is_using_pointer());
    }

    #[test]
    fn what_never_rests_is_not_chased() {
        let mut s = Screen::new();
        s.frame(vec![moved(50.0, 15.0)], |_, _| vec![row(1, 0.0)]);
        // A row that flees from the pointer.
        let flee = |_: usize, before: &[Answer]| vec![row(1, if before.first().map_or(false, |r| r.pointed) { 100.0 } else { 0.0 })];
        let mut again = 0;
        for _ in 0..10 {
            s.frame(vec![], flee);
            assert!(s.runs <= 2);
            again += usize::from(s.out.repaint_after.is_some());
        }
        assert!(again <= 5, "{again}");
    }

    /// What is shown is what another look at it would show, and the pointer is not aimed more
    /// often than needed.
    #[test]
    fn a_frame_shows_what_the_next_one_would() {
        let mut seed = 5_u64;
        let mut next = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let mut s = Screen::new();
        let (mut top, mut twice) = (0.0, 0);
        for step in 0..3000 {
            let mut events = Vec::new();
            match next(3) {
                0 => top = next(80) as f32 - 40.0,
                1 => events.push(moved(50.0, next(200) as f32)),
                _ => {}
            }
            let rows = |_: usize, _: &[Answer]| (0..6).map(|i| row(i, top + 45.0 * i as f32)).collect::<Vec<_>>();
            let before = s.g.lasers[1].aim.searches;
            let shown = s.frame(events, rows).pop().unwrap();
            assert!(s.runs <= 2 && s.g.lasers[1].aim.searches - before <= s.runs, "{step}");
            assert_eq!(s.out.repaint_after, None);
            twice += usize::from(s.runs == 2);
            let before = s.g.lasers[1].aim.searches;
            assert_eq!(s.frame(vec![], rows), [shown], "{step}");
            assert_eq!(s.g.lasers[1].aim.searches, before, "nothing moved");
        }
        assert!(twice > 200, "{twice}");
    }

    fn by(hand: Hand, x: f32, y: f32, pressed: bool) -> Event {
        Event::PointerButton { hand, pos: xy(x, y), button: Button::Primary, pressed }
    }
    fn to(hand: Hand, x: f32, y: f32) -> Event {
        Event::PointerMoved(hand, xy(x, y))
    }
    use Hand::{Left, Right};

    #[test]
    fn what_one_hand_holds_the_other_may_only_point_at() {
        let mut s = Screen::new();
        let rows = |_: usize, _: &[Answer]| vec![row(1, 0.0), row(2, 40.0)];
        s.frame(vec![], rows);
        s.frame(vec![by(Left, 50.0, 15.0, true)], rows);
        let r = s.frame(vec![by(Right, 50.0, 15.0, true)], rows);
        assert!(r[0][0].held && r[0][0].hand == Some(Left));
        let r = s.frame(vec![by(Right, 50.0, 15.0, false)], rows);
        assert!(r[0][0].held && !r[0][0].clicked);
        // Another one it may press meanwhile, and both count.
        s.frame(vec![by(Right, 50.0, 55.0, true)], rows);
        let r = s.frame(vec![by(Left, 50.0, 15.0, false), by(Right, 50.0, 55.0, false)], rows);
        assert_eq!([0, 1].map(|i| (r[0][i].clicked, r[0][i].hand)), [(true, Some(Left)), (true, Some(Right))]);
        // In one frame: the first is the holder, and once it let go the other may.
        let r = s.frame(vec![by(Right, 50.0, 15.0, true), by(Left, 50.0, 15.0, true)], rows);
        assert_eq!(r[0][0].hand, Some(Right));
        s.frame(vec![by(Left, 50.0, 15.0, false)], rows);
        let r = s.frame(vec![by(Right, 50.0, 15.0, false), by(Left, 50.0, 15.0, true)], rows);
        assert!(r[0][0].clicked && r[0][0].held && r[0][0].hand == Some(Left));
    }

    #[test]
    fn a_hand_that_changes_nothing_builds_nothing() {
        let mut s = Screen::new();
        let rows = |_: usize, _: &[Answer]| vec![row(1, 0.0), row(2, 40.0), row(3, 80.0)];
        s.frame(vec![to(Left, 50.0, 15.0), to(Right, 50.0, 55.0)], rows);
        s.frame(vec![], rows);
        let mut moves = |events: Vec<Event>| {
            s.time += 0.01;
            s.g.only_moves(s.time, &events)
        };
        assert!(moves(vec![to(Left, 52.0, 16.0), to(Right, 48.0, 57.0)]));
        assert!(!moves(vec![to(Left, 50.0, 95.0)]), "another row");
        assert!(moves(vec![to(Left, 50.0, 55.0), to(Right, 50.0, 15.0)]), "they change places");
        assert!(!moves(vec![to(Left, 50.0, 15.0)]), "nobody is left on the second");
        s.frame(vec![to(Left, 50.0, 15.0)], rows);
        // One holds a row and is still.
        s.frame(vec![by(Left, 50.0, 15.0, true)], rows);
        s.frame(vec![], rows);
        let mut moves = |events: Vec<Event>| {
            s.time += 0.01;
            s.g.only_moves(s.time, &events)
        };
        assert!(moves(vec![to(Right, 60.0, 20.0)]));
        assert!(!moves(vec![to(Right, 60.0, 55.0)]));
        assert!(!moves(vec![to(Left, 60.0, 15.0)]), "what is held may be dragged");
    }

    #[test]
    fn a_still_hand_costs_no_more_searches() {
        let mut s = Screen::new();
        let count = |s: &Screen| s.g.lasers.iter().map(|l| l.aim.searches).sum::<usize>();
        s.frame(vec![to(Left, 50.0, 15.0), to(Right, 50.0, 55.0)], |_, _| vec![row(1, 0.0), row(2, 40.0)]);
        let before = count(&s);
        s.frame(vec![to(Right, 50.0, 57.0)], |_, _| vec![row(1, 0.0), row(2, 40.0)]);
        assert_eq!(count(&s) - before, 1);
        let before = count(&s);
        s.frame(vec![], |_, _| vec![row(1, -40.0), row(2, 0.0)]);
        assert_eq!((s.runs, count(&s) - before), (2, 2));
    }

    /// Each hand has a part of the screen for itself: there everything is as if the other hand
    /// did not exist, whichever hand it is.
    #[test]
    fn neither_hand_changes_what_the_other_does() {
        let mut seed = 7_u64;
        let mut next = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let senses = [React::Click, React::Drag, React::Both];
        let widgets = |_: usize, _: &[Answer]| {
            let part = |i: u32| (0..6).map(move |n| (10 * i + n, Rect::new(xy(500.0 * i as f32, 40.0 * n as f32), xy(100.0, 30.0)), senses[n as usize % 3]));
            part(0).chain(part(1)).collect::<Vec<_>>()
        };
        // Both hands; the left one alone; what the right one does, done by the left one.
        let mut screens = [Screen::new(), Screen::new(), Screen::new()];
        screens.iter_mut().for_each(|s| drop(s.frame(vec![], widgets)));
        let (mut at, mut down, mut clicks) = ([xy(0.0, 0.0), xy(500.0, 0.0)], [false; 2], 0);
        for step in 0..5000 {
            let mut events: [Vec<Event>; 3] = Default::default();
            for i in 0..2 {
                let mut make = |hand: Hand| match next(8) {
                    0..=3 => {
                        at[i] += xy(next(21) as f32 - 10.0, next(21) as f32 - 10.0);
                        at[i] = xy(at[i].x.clamp(500.0 * i as f32, 500.0 * i as f32 + 130.0), at[i].y.clamp(0.0, 240.0));
                        vec![to(hand, at[i].x, at[i].y)]
                    }
                    4 | 5 => {
                        down[i] = !down[i];
                        vec![by(hand, at[i].x, at[i].y, down[i])]
                    }
                    6 if next(4) == 0 => {
                        down[i] = false;
                        vec![if next(2) == 0 { Event::PointerGone(hand) } else { Event::PointerCancelled(hand) }]
                    }
                    _ => vec![],
                };
                let mine = make(Left);
                let as_right = |e: &Event| match e.clone() {
                    Event::PointerMoved(_, p) => Event::PointerMoved(Right, p),
                    Event::PointerButton { pos, button, pressed, .. } => Event::PointerButton { hand: Right, pos, button, pressed },
                    Event::PointerGone(_) => Event::PointerGone(Right),
                    _ => Event::PointerCancelled(Right),
                };
                events[0].extend(mine.iter().map(|e| if i == 0 { e.clone() } else { as_right(e) }));
                events[1 + i] = mine;
            }
            let [both, left, right] = [0, 1, 2].map(|i| screens[i].frame(std::mem::take(&mut events[i]), widgets));
            let plain = |r: &Answer| Answer { hand: None, ..r.clone() };
            for n in 0..6 {
                assert_eq!(plain(&both[0][n]), plain(&left[0][n]), "{step}, left");
                assert_eq!(plain(&both[0][6 + n]), plain(&right[0][6 + n]), "{step}, right");
                clicks += usize::from(both[0][n].clicked);
            }
            assert_eq!([both.len(), left.len(), right.len()], [1; 3]);
        }
        assert!(clicks > 100, "{clicks}");
    }
}
