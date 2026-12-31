//! What one surface remembers between frames: where its widgets were, what the pointers are
//! doing to them, running animations, and when to draw next.
//!
//! A screen is built anew each frame, so a widget is told what happened to it from where it
//! was in the last frame. If that turns out to be wrong, it is built once more (see `end`).

use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use crate::answer::{Answer, Drag, React};
use crate::color::Color;
use crate::controls::{self, Looks};
use crate::part::{Block, Frame, Gaps};
use crate::{field, number, picker, scroll};
use crate::draw::{Clipped, DrawList, GlyphRun, Shape};
use crate::geom::{Xy, Rect};
use crate::hash::{Map, Quick};
use crate::hands::{Doings, Laser};
use crate::hit::{Widget, REACH};
use crate::input::{Act, Event, Hand, Key, Pointer};
use crate::popup::Over;
use crate::scroll::ScrollStyle;
use crate::text::{Text, TextStyle};

/// The longest a round takes (see `Gui::round`), in seconds: what a screen shows may also
/// change by itself.
const ROUND: f64 = 1.0;
/// One turn of the stick or the wheel goes on until a pause of this length (seconds).
pub(crate) const TURN: f64 = 0.4;
/// Upper bounds on per-surface state maps so dynamic widget ids do not accumulate forever.
/// A busy settings page has ~200 texts/blocks (`text::MAX_RUNS` = 1024) and < 30 stateful controls.
const MAX_ANIMATIONS: usize = 512;
const MAX_BLOCKS: usize = 512;
const MAX_WIDGET_STATES: usize = 256;

/// Names a widget; the same in every frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(u64);

impl Id {
    pub fn new(name: impl Hash) -> Self {
        Self(0).with(name)
    }
    /// A child of this one.
    pub fn with(self, name: impl Hash) -> Self {
        let mut h = Quick::default();
        self.0.hash(&mut h);
        name.hash(&mut h);
        Self(h.finish())
    }
}

/// Higher ones lie in front.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Layer(pub u8);

impl Layer {
    pub const MAIN: Self = Self(0);
    /// Opened lists.
    pub const POPUP: Self = Self(1);
    pub const TOOLTIP: Self = Self(2);
}

/// When to draw the surface again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Output {
    /// In seconds from this frame. None: only when something happens.
    pub repaint_after: Option<f64>,
    /// Build the surface again (with no input, at the same time) before showing it: something
    /// had to be measured first, or the pointer turned out to be on something else.
    pub rebuild: bool,
}

pub struct Gui {
    time: f64,
    pub(crate) lasers: [Laser; 2],
    /// What they did in this frame, in order.
    pub(crate) acts: Vec<(Hand, Act)>,
    events: Vec<Event>,
    widgets: Vec<Widget>,
    /// The last frame's, from back to front.
    pub(crate) before: Vec<Widget>,
    pub(crate) repaint_after: Option<f64>,
    /// The last frame asked for this one at once.
    running: bool,
    /// The last frame was built twice, did not come to rest and asked for this one.
    settling: bool,
    /// This frame is to be followed by another one (see `end`), also if it is built twice.
    has_input: bool,
    animations: Map<Id, Change>,
    pub(crate) kept: Memory,
    /// A number is to be typed, so the keyboard should come. For the screen to take.
    pub wants_typing: bool,
    /// The parts of the screen as they came out last (SPEC 2.3).
    pub(crate) blocks: Map<Id, Block>,
    /// Parts out of sight are built once in each round, as they may have changed.
    pub(crate) round: u32,
    round_began: f64,
    /// The last frame had input that may have changed what was built before it was handled.
    changed: bool,
    /// What the sizes of all parts depend on.
    measures: (f32, f32, f32, f32, Gaps),
    /// What else of the pointers' places the screen used.
    pub(crate) watched: RefCell<Vec<Watched>>,
    /// The next move has to build the screen.
    minds_moves: bool,
    /// Something was dragged on in the last frame, or is elsewhere now. That can change the whole
    /// screen (a slider for the size of everything), so the next frame builds it.
    dragged_on: bool,
    /// How many shapes `end` left; the rest came by `draw_on_top`.
    drawn: usize,
    text: Rc<RefCell<Text>>,
    /// The texts of the last frame, in the order they were asked for; up to `next_text`, of
    /// this one. A screen mostly says the same again, so the next one is known without a search.
    said: Vec<Said>,
    next_text: usize,
    /// What all of them depend on: pixels per point, `text_scale`, `Text::generation`.
    said_with: (f32, f32, u64),
    ppp: f32,
    /// One for each layer.
    lists: [DrawList; 3],
    rebuild: bool,
    rebuilt: bool,
    /// What can be scrolled, inner ones first (of the last frame while this one begins).
    pub(crate) scrollers: Vec<Scroller>,
    /// What the area around it should scroll to.
    pub(crate) reveal: Option<Rect>,
    /// The field that gets what is typed, and that of the last frame.
    focus: Option<Id>,
    had_focus: Option<Id>,
    copied: Option<String>,
    pub(crate) over: Over,
    /// How far beside a widget the pointer still means it. 0 where something else is to be
    /// pointed at there.
    pub reach: f32,
    /// The whole surface; lists and tooltips stay inside.
    pub screen: Rect,
    /// Around lists and tooltips.
    pub popup_frame: Frame,
    /// What every part starts with.
    pub spacing: Gaps,
    /// How widgets look.
    pub looks: Looks,
    pub text_color: Color,
    /// Of texts that do not say it, in points.
    pub text_size: f32,
    pub mono_size: f32,
    /// Makes the letters of all texts larger (`TextStyle::scale`).
    pub text_scale: f32,
    /// Behind every other row of a table.
    pub stripe: Color,
    /// What cannot be used fades towards this.
    pub ground: Color,
    pub scroll_style: ScrollStyle,
    /// How long things take to appear or change, in seconds.
    pub animation_time: f32,
}

/// The screen asked whether a pointer is in `rect`.
#[derive(Clone, Copy)]
pub(crate) struct Watched {
    pub rect: Rect,
    /// And whether something lies over it, seen from this layer.
    pub layer: Option<Layer>,
    pub inside: bool,
}

/// What widgets remember between frames, for each kind of them.
#[derive(Default)]
pub(crate) struct Memory {
    pub scrolls: Map<Id, scroll::State>,
    pub fields: Map<Id, field::Typing>,
    pub folds: Map<Id, controls::Fold>,
    pub pickers: Map<Id, picker::Picked>,
    /// Numbers that are being typed.
    typed: Map<Id, String>,
    /// What each hand drags.
    pub grabs: [number::Grab; 2],
    shown: Map<Id, u64>,
}

struct Said {
    text: Box<str>,
    /// As asked for, without `text_scale`.
    style: TextStyle,
    run: Arc<GlyphRun>,
}

/// Something that was switched on or off.
struct Change {
    on: bool,
    /// How far it was on when that happened.
    from: f32,
    since: f64,
    /// The last frame (`over.frame()`) it was asked for.
    seen: u64,
}

pub(crate) struct Scroller {
    pub id: Id,
    /// What drags it: its contents and its bar.
    pub page: Id,
    pub bar: Id,
    pub axis: usize,
    pub rect: Rect,
    pub layer: Layer,
    /// Its contents can move down (right), and up (left).
    pub can: (bool, bool),
}


/// A pixels-per-point that can be divided by: finite and positive,
/// clamped to a plausible scale; anything else is 1.
pub(crate) fn sane_ppp(ppp: f32) -> f32 {
    if ppp.is_finite() && ppp > 0.0 {
        ppp.clamp(0.01, 16.0)
    } else {
        1.0
    }
}

impl Gui {
    /// `text` is shared by all surfaces.
    pub fn new(text: Rc<RefCell<Text>>) -> Self {
        Self {
            time: 0.0,
            lasers: Default::default(),
            acts: Vec::new(),
            events: Vec::new(),
            widgets: Vec::new(),
            watched: RefCell::default(),
            minds_moves: false,
            dragged_on: false,
            drawn: 0,
            before: Vec::new(),
            repaint_after: None,
            running: false,
            settling: false,
            has_input: false,
            animations: Map::default(),
            kept: Memory::default(),
            wants_typing: false,
            blocks: Map::default(),
            round: 0,
            round_began: f64::NEG_INFINITY,
            changed: false,
            measures: (0.0, 0.0, 0.0, 0.0, Gaps::default()),
            text,
            said: Vec::new(),
            next_text: 0,
            said_with: (0.0, 0.0, 0),
            ppp: 1.0,
            lists: Default::default(),
            rebuild: false,
            rebuilt: false,
            scrollers: Vec::new(),
            reveal: None,
            focus: None,
            had_focus: None,
            copied: None,
            over: Over::default(),
            reach: REACH,
            screen: Rect::ALL,
            popup_frame: Frame::default(),
            spacing: Gaps::default(),
            looks: Looks::default(),
            text_color: Color::rgb(140, 140, 140),
            text_size: 14.0,
            mono_size: 13.0,
            text_scale: 1.0,
            stripe: Color::TRANSPARENT,
            ground: Color::rgb(27, 27, 27),
            scroll_style: ScrollStyle::default(),
            animation_time: 1.0 / 12.0,
        }
    }

    /// `time` in seconds, from any fixed start. `ppp`: pixels per point
    /// (sanitised by [`sane_ppp`]: it must be a positive scale).
    pub fn begin(&mut self, time: f64, ppp: f32, events: Vec<Event>) {
        let ppp = sane_ppp(ppp);
        self.time = time;
        self.repaint_after = None;
        self.move_pointers(time, &events);
        self.has_input |= events.iter().any(changes_the_screen);
        self.events = events;
        self.begin_round(ppp);
        self.reveal = None;
        self.had_focus = self.focus;
        if self.key_pressed(Key::Escape) || self.key_pressed(Key::Tab) {
            self.focus = None;
        }
        self.turn_wheels();
        self.look(self.places());
        // Some things look at what was pointed at in the frame before.
        self.minds_moves = !self.points_as_before(self.places());
        self.widgets.clear();
        self.watched.get_mut().clear();
        self.lists.iter_mut().for_each(DrawList::clear);
        self.ppp = ppp;
        self.next_text = 0;
        let with = (ppp, self.text_scale, self.text.borrow().generation());
        if std::mem::replace(&mut self.said_with, with) != with {
            self.said.clear();
        }
        self.follow_pointers();
        self.scrollers.clear();
        for (l, hand) in self.lasers.iter().zip(Hand::ALL) {
            self.over.follow(hand, &l.aim.hovered, l.is_quiet(time), time);
        }
        self.over.has_tooltip.clear();
    }

    /// The next frame also builds what is out of sight.
    pub fn build_all(&mut self) {
        self.round_began = f64::NEG_INFINITY;
    }

    /// Pointing and scrolling change nothing out of sight; anything else may, also what lies
    /// above the widget it was for and was built before.
    fn begin_round(&mut self, ppp: f32) {
        let measures = (ppp, self.text_scale, self.text_size, self.mono_size, self.spacing);
        let quiet = self.events.iter().all(|e| matches!(e, Event::PointerMoved(..) | Event::Scroll(..) | Event::Notch(_)));
        let changed = std::mem::replace(&mut self.changed, !quiet);
        if !quiet || changed || measures != self.measures || self.time - self.round_began >= ROUND {
            self.round = self.round.wrapping_add(1);
            self.round_began = self.time;
            self.measures = measures;
        }
    }

    /// The next frame may scroll it (see `turn_wheels`).
    pub(crate) fn can_scroll(&mut self, s: Scroller) {
        self.scrollers.push(s);
    }

    /// Places a widget and tells what happened to it. `clip`: the part of the surface it can
    /// be seen in.
    pub fn interact(&mut self, id: Id, rect: Rect, clip: Rect, layer: Layer, sense: React, enabled: bool) -> Answer {
        let w = Widget { id, layer, rect: rect.intersect(clip), sense: if enabled { sense } else { React::Point }, dead: !enabled && sense != React::Point };
        self.widgets.push(w);

        let Doings { hand, contains, hovered, pressed, clicked, dragged, drag_started, drag_stopped, cancelled } = self.doings(id);
        let (pressed, clicked, dragged, drag_stopped) = (enabled && pressed, enabled && sense.clicks() && clicked, enabled && dragged, enabled && drag_stopped);
        let pointer = hand.map(|h| self.pointer(h));
        let by = pointer.filter(|_| dragged).map_or(Xy::ZERO, Pointer::delta);
        let drag = Drag { on: dragged, began: enabled && drag_started, ended: drag_stopped, by };
        let at = pointer.filter(|_| pressed || clicked || drag_stopped).and_then(Pointer::acted_at);
        let r = Answer { id, rect, on: enabled, clicked, pointed: enabled && hovered, held: pressed, drag, touched: contains, cancelled, hand, at };
        // Not for what cannot be typed into either, should it have got the name of a field.
        if !enabled || sense == React::Point || self.is_pressed_beside(id) {
            self.unfocus(id);
        }
        r
    }

    fn has_a_name_each(&self) -> bool {
        let mut names = std::collections::HashSet::new();
        self.widgets.iter().all(|w| names.insert(w.id))
    }
    pub(crate) fn widget_count(&self) -> usize {
        self.widgets.len()
    }
    /// One of the widgets placed since then is held or typed into.
    pub(crate) fn uses_widget_since(&self, count: usize) -> bool {
        let (focus, held) = (self.focus, self.held());
        (focus.is_some() || held != [None; 4]) && self.widgets[count..].iter().any(|w| focus == Some(w.id) || held.contains(&Some(w.id)))
    }

    /// What is typed goes to the field of this id.
    pub fn focus(&mut self, id: Id) {
        if self.focus != Some(id) {
            self.focus = Some(id);
            self.request_repaint();
        }
    }
    pub(crate) fn unfocus(&mut self, id: Id) {
        if self.focus == Some(id) {
            self.focus = None;
        }
    }
    pub fn has_focus(&self, id: Id) -> bool {
        self.focus == Some(id)
    }
    /// After the field was shown: typing into it ended in this frame.
    pub fn lost_focus(&self, id: Id) -> bool {
        self.had_focus == Some(id) && self.focus != Some(id)
    }
    pub(crate) fn copy(&mut self, text: String) {
        self.copied = Some(text);
    }
    /// After `end`: what the user copied or cut, for the clipboard.
    pub fn take_copied(&mut self) -> Option<String> {
        self.copied.take()
    }
    /// Some field is typed into.
    pub fn wants_keyboard(&self) -> bool {
        self.focus.is_some()
    }
    /// After `end`: where something can be clicked, as far as it can be seen.
    pub fn pressable(&self) -> impl Iterator<Item = Rect> + '_ {
        self.before.iter().filter(|w| w.sense.clicks() && !w.rect.is_empty()).map(|w| w.rect)
    }
    pub fn pointer(&self, hand: Hand) -> &Pointer {
        &self.lasers[hand as usize].pointer
    }
    /// The next press of `hand` may stray this far (points) and still be a click, or further if
    /// that is little.
    pub fn allow(&mut self, hand: Hand, slack: f32) {
        self.lasers[hand as usize].pointer.allow(slack);
    }
    /// What the hands pressed and let go in this frame, in the order it happened. For a screen
    /// that asks for presses itself; it has to look what was where.
    pub fn acts(&self) -> &[(Hand, Act)] {
        &self.acts
    }
    /// After `end`: a pointer is on a widget or holds one, so what lies behind the surface
    /// should not get it.
    pub fn wants_pointer(&self) -> bool {
        // An edge alone is nowhere, as in the aiming.
        self.is_using_pointer() || self.places().into_iter().flatten().any(|p| self.before.iter().any(|w| !w.rect.is_empty() && w.rect.contains(p)))
    }
    /// A pointer is in `rect`, and nothing lies over it there.
    pub(crate) fn points_at(&self, rect: Rect, layer: Layer) -> bool {
        if rect.is_empty() {
            return false;
        }
        let inside = self.is_inside(rect, Some(layer), self.places());
        self.watched.borrow_mut().push(Watched { rect, layer: Some(layer), inside });
        inside
    }
    pub(crate) fn is_inside(&self, rect: Rect, layer: Option<Layer>, places: [Option<Xy>; 2]) -> bool {
        !rect.is_empty() && places.into_iter().flatten().any(|p| rect.contains(p) && !layer.is_some_and(|l| self.over.covers(l, p)))
    }
    /// For a screen that looks at `Pointer::pos` itself: it looks different when the first
    /// pointer gets into `rect` or the last one out of it. Otherwise moves may not build it.
    pub fn watch(&self, rect: Rect) {
        let inside = self.is_inside(rect, None, self.places());
        self.watched.borrow_mut().push(Watched { rect, layer: None, inside });
    }
    /// Instead of a frame: takes the pointers along if that is all that happened and the
    /// screen would come out the same. False: nothing is done, the screen must be built (with
    /// these events).
    pub fn only_moves(&mut self, time: f64, events: &[Event]) -> bool {
        if self.running || self.minds_moves || self.dragged_on {
            return false;
        }
        let mut places = self.places();
        for e in events {
            let Event::PointerMoved(hand, p) = e else { return false };
            // What is held may be dragged.
            if self.lasers[*hand as usize].is_used() {
                return false;
            }
            places[*hand as usize] = Some(*p);
        }
        self.look(places);
        if !self.points_as_before(places) {
            return false;
        }
        self.keep_answers();
        self.move_pointers(time, events);
        true
    }
    pub fn time(&self) -> f64 {
        self.time
    }
    pub fn events(&self) -> &[Event] {
        &self.events
    }
    pub fn key_pressed(&self, wanted: Key) -> bool {
        self.events.iter().any(|e| matches!(e, Event::Key { key, pressed: true, .. } if *key == wanted))
    }

    pub fn request_repaint(&mut self) {
        self.request_repaint_after(0.0);
    }
    /// The soonest request counts.
    pub fn request_repaint_after(&mut self, seconds: f64) {
        self.repaint_after = Some(self.repaint_after.map_or(seconds, |s| s.min(seconds)));
    }

    /// For what had to be measured before it can be shown (see `Output::rebuild`).
    pub(crate) fn request_rebuild(&mut self) {
        self.rebuild = true;
    }

    pub(crate) fn list(&mut self, layer: Layer) -> &mut DrawList {
        &mut self.lists[usize::from(layer.0).min(2)]
    }
    /// Everything drawn in this frame, after `end`.
    pub fn shapes(&self) -> &DrawList {
        &self.lists[0]
    }
    /// After `end`: over everything else, instead of what the last call drew.
    pub fn draw_on_top(&mut self, shapes: impl IntoIterator<Item = Shape>) {
        let (n, clip) = (self.drawn, self.screen);
        let items = &mut self.lists[0].items;
        items.truncate(n);
        items.extend(shapes.into_iter().map(|shape| Clipped { clip, shape }));
    }
    pub fn layout_text(&mut self, text: &str, style: &TextStyle) -> Arc<GlyphRun> {
        let i = self.next_text;
        self.next_text += 1;
        if let Some(s) = self.said.get(i).filter(|s| *s.text == *text && s.style == *style) {
            return s.run.clone();
        }
        let run = self.text.borrow_mut().layout(text, &style.scaled(style.scale * self.text_scale), self.ppp);
        let said = Said { text: text.into(), style: *style, run: run.clone() };
        match self.said.get_mut(i) {
            Some(s) => *s = said,
            None => self.said.push(said),
        }
        run
    }
    /// Where the cursor stands before each letter of a text in one row, and after the last.
    pub(crate) fn carets(&self, text: &str, style: &TextStyle) -> Arc<[f32]> {
        self.text.borrow_mut().carets(text, &style.scaled(style.scale * self.text_scale), self.ppp)
    }
    /// The middle of the nearest pixel: thin lines are sharp there.
    pub fn pixel_center(&self, v: f32) -> f32 {
        ((v * self.ppp - 0.5).round() + 0.5) / self.ppp
    }
    pub fn pixels_per_point(&self) -> f32 {
        self.ppp
    }

    /// What was typed for a number so far; None: it is not typed over. It is gone unless it
    /// is kept again.
    pub fn take_typed(&mut self, id: Id) -> Option<String> {
        self.kept.typed.remove(&id)
    }
    pub fn keep_typed(&mut self, id: Id, text: String) {
        self.kept.typed.insert(id, text);
    }
    /// `id` showed something else when this was last asked (not the first time).
    pub fn shows_other(&mut self, id: Id, now: u64) -> bool {
        self.kept.shown.insert(id, now).is_some_and(|last| last != now)
    }

    /// Goes from 0 (off) to 1 (on) and back, evenly within `seconds`. Starts where `on` says.
    pub fn animate(&mut self, id: Id, on: bool, seconds: f32) -> f32 {
        let (time, frame) = (self.time, self.over.frame());
        let target = f32::from(u8::from(on));
        let c = self.animations.entry(id).or_insert(Change { on, from: target, since: time, seen: frame });
        let at = |c: &Change| {
            let way = if seconds > 0.0 { (time - c.since) as f32 / seconds } else { 1.0 };
            (if c.on { c.from + way } else { c.from - way }).clamp(0.0, 1.0)
        };
        if c.on != on {
            *c = Change { on, from: at(c), since: time, seen: frame };
        } else {
            c.seen = frame;
        }
        let value = at(c);
        if value != target {
            self.request_repaint();
        }
        value
    }

    /// The same, slow at both ends.
    pub fn animate_soft(&mut self, id: Id, on: bool, seconds: f32) -> f32 {
        let v = self.animate(id, on, seconds);
        v * v * (3.0 - 2.0 * v)
    }

    pub fn end(&mut self) -> Output {
        let [main, front @ ..] = &mut self.lists;
        front.iter_mut().for_each(|l| main.items.append(&mut l.items));
        self.drawn = main.items.len();
        self.said.truncate(self.next_text);
        if self.focus == self.had_focus && !self.widgets.iter().any(|w| Some(w.id) == self.focus) {
            self.focus = None;
        }
        debug_assert!(self.has_a_name_each(), "two widgets with one name: only one of them would work");
        self.widgets.sort_by_key(|w| w.layer);
        // Those out of sight come and go.
        let seen = |w: &&Widget| w.rect.width() > 0.0 && w.rect.height() > 0.0;
        let moved = !self.widgets.iter().filter(seen).eq(self.before.iter().filter(seen));
        std::mem::swap(&mut self.before, &mut self.widgets);
        let drag_moved = moved && self.has_drag_moved(&self.widgets);
        self.dragged_on = drag_moved || self.is_dragged_on() || (self.rebuilt && self.dragged_on);
        let current_frame = self.over.frame();
        self.over.end_frame();
        self.prune_state(current_frame);
        self.drop_what_is_gone();
        let mut unsettled = std::mem::take(&mut self.rebuild);
        if moved {
            // Something else may be under the pointer now.
            self.look_anew();
            if self.points_as_before(self.places()) {
                self.keep_answers();
            } else {
                unsettled = true;
            }
        }
        // Once is enough; what still does not rest gets one frame more. Never round and round.
        self.rebuilt = unsettled && !self.rebuilt;
        if !self.rebuilt {
            self.settling = (unsettled || drag_moved) && !self.settling;
            // What was built before an input was handled, or before the app did what the screen
            // asked it for, shows the state before that.
            if std::mem::take(&mut self.has_input) || self.settling {
                self.request_repaint();
            }
        }
        self.running = self.repaint_after == Some(0.0);
        Output { repaint_after: self.repaint_after, rebuild: self.rebuilt }
    }

    fn prune_state(&mut self, current_frame: u64) {
        if self.animations.len() > MAX_ANIMATIONS {
            let mut seen: Vec<u64> = self.animations.values().map(|c| c.seen).collect();
            let (_, mid, _) = seen.select_nth_unstable(MAX_ANIMATIONS / 2);
            let cutoff = *mid;
            self.animations.retain(|_, c| c.seen > cutoff || c.seen >= current_frame);
        }
        if self.blocks.len() > MAX_BLOCKS {
            let round = self.round;
            self.blocks.retain(|_, b| b.round == round);
        }
        let scrollers = &self.scrollers;
        if self.kept.scrolls.len() > MAX_WIDGET_STATES {
            self.kept.scrolls.retain(|id, _| scrollers.iter().any(|s| s.id == *id));
        }
        let focus = self.focus;
        let before = &self.before;
        let is_live = |id: &Id| before.iter().any(|w| w.id == *id);
        if self.kept.fields.len() > MAX_WIDGET_STATES {
            self.kept.fields.retain(|id, _| focus == Some(*id) || is_live(id));
        }
        if self.kept.typed.len() > MAX_WIDGET_STATES {
            self.kept.typed.retain(|id, _| focus == Some(*id) || is_live(id));
        }
        if self.kept.folds.len() > MAX_WIDGET_STATES {
            self.kept.folds.retain(|id, _| is_live(id));
        }
        if self.kept.pickers.len() > MAX_WIDGET_STATES {
            self.kept.pickers.retain(|id, _| is_live(id));
        }
        if self.kept.shown.len() > MAX_WIDGET_STATES {
            self.kept.shown.retain(|id, _| is_live(id));
        }
    }

    /// Drops CPU-side frame caches (draw lists, laid-out texts, hit-test and layout caches)
    /// when a surface stays hidden. User-facing widget state (`kept`) is preserved.
    pub fn release_cache(&mut self) {
        for l in &mut self.lists {
            l.items.clear();
            l.items.shrink_to_fit();
        }
        self.drawn = 0;
        self.said.clear();
        self.said.shrink_to_fit();
        self.next_text = 0;
        self.widgets.clear();
        self.widgets.shrink_to_fit();
        self.before.clear();
        self.before.shrink_to_fit();
        self.watched.get_mut().clear();
        self.watched.get_mut().shrink_to_fit();
        self.scrollers.clear();
        self.scrollers.shrink_to_fit();
        self.events.clear();
        self.events.shrink_to_fit();
        self.acts.clear();
        self.acts.shrink_to_fit();
        self.blocks.clear();
        self.blocks.shrink_to_fit();
        self.animations.clear();
        self.animations.shrink_to_fit();
        self.over.clear_cache();
        // Force a full build before `only_moves` can reuse empty draw lists.
        self.minds_moves = true;
    }
}

/// It may change what was built already in the same frame. The others only do what is known
/// before anything is placed.
fn changes_the_screen(e: &Event) -> bool {
    !matches!(e, Event::PointerMoved(..) | Event::PointerGone(_) | Event::PointerCancelled(_) | Event::Scroll(..) | Event::Notch(_))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::xy;
    use crate::input::Button;
    use crate::text::FixedWidth;

    fn square(x: f32, y: f32, size: f32) -> Rect {
        Rect::new(xy(x, y), xy(size, size))
    }

    fn button(pos: Xy, pressed: bool) -> Event {
        Event::PointerButton { hand: Hand::MOUSE, pos, button: Button::Primary, pressed }
    }

    /// One frame with widgets of (layer, rect, sense), named by their index.
    fn frame(g: &mut Gui, time: f64, events: Vec<Event>, widgets: &[(Layer, Rect, React)]) -> (Vec<Answer>, Output) {
        g.begin(time, 1.0, events);
        let r = widgets.iter().enumerate().map(|(i, (l, r, s))| g.interact(Id::new(i), *r, Rect::ALL, *l, *s, true)).collect();
        (r, g.end())
    }

    #[test]
    fn an_open_list_keeps_clicks_from_what_is_behind() {
        let mut g = Gui::new(Text::shared(FixedWidth));
        // The list is made first but lies in front.
        let w = [(Layer::POPUP, square(0.0, 0.0, 50.0), React::Click), (Layer::MAIN, square(0.0, 0.0, 80.0), React::Click)];
        let p = xy(20.0, 20.0);
        frame(&mut g, 0.0, vec![], &w);
        frame(&mut g, 0.1, vec![button(p, true)], &w);
        let (r, _) = frame(&mut g, 0.2, vec![button(p, false)], &w);
        assert!(r[0].clicked && !r[1].clicked);
        let (r, _) = frame(&mut g, 0.3, vec![Event::PointerMoved(Hand::MOUSE, xy(70.0, 70.0))], &w);
        assert!(!r[0].pointed && r[1].pointed);
    }

    #[test]
    fn rests_when_nothing_happens() {
        let mut g = Gui::new(Text::shared(FixedWidth));
        let w = [(Layer::MAIN, square(0.0, 0.0, 50.0), React::Click)];
        assert_eq!(frame(&mut g, 0.0, vec![], &w).1.repaint_after, None, "new widgets, but nothing points at them");
        assert_eq!(frame(&mut g, 0.1, vec![], &w).1.repaint_after, None);
        let moved = |x: f32| vec![Event::PointerMoved(Hand::MOUSE, xy(x, 10.0))];
        let (r, o) = frame(&mut g, 0.2, moved(10.0), &w);
        assert!(r[0].pointed, "at once");
        assert_eq!(o.repaint_after, None, "a plain move is done in one frame");
        assert_eq!(frame(&mut g, 0.3, vec![button(xy(10.0, 10.0), true)], &w).1.repaint_after, Some(0.0));
        // A widget that moves in every frame is not chased.
        let mut again = 0;
        for i in 0..10 {
            let w = [(Layer::MAIN, square(i as f32, 0.0, 50.0), React::Click)];
            again += i32::from(frame(&mut g, 1.0 + i as f64, vec![], &w).1.repaint_after.is_some());
        }
        assert!(again <= 5, "{again}");
    }

    #[test]
    fn an_edge_alone_is_nowhere() {
        let mut g = Gui::new(Text::shared(FixedWidth));
        // No area: a line where the pointer stands.
        let w = [(Layer::MAIN, Rect::new(xy(10.0, 0.0), xy(0.0, 50.0)), React::Click)];
        frame(&mut g, 0.0, vec![Event::PointerMoved(Hand::MOUSE, xy(10.0, 10.0))], &w);
        assert!(!g.wants_pointer());
        assert!(!g.is_inside(w[0].1, None, g.places()));
        let w = [(Layer::MAIN, square(0.0, 0.0, 50.0), React::Click)];
        frame(&mut g, 0.1, vec![], &w);
        assert!(g.wants_pointer() && g.is_inside(w[0].1, None, g.places()));
    }

    #[test]
    fn the_soonest_repaint_counts() {
        let mut g = Gui::new(Text::shared(FixedWidth));
        g.begin(0.0, 1.0, vec![]);
        for s in [0.5, 0.1, 3.0] {
            g.request_repaint_after(s);
        }
        assert_eq!(g.end().repaint_after, Some(0.1));
    }

    #[test]
    fn what_was_typed_is_kept_for_its_number_only() {
        let mut g = Gui::new(Text::shared(FixedWidth));
        let id = Id::new("a");
        g.keep_typed(id, "5".into());
        frame(&mut g, 0.0, vec![], &[]);
        assert_eq!(g.take_typed(id.with(1)), None);
        assert_eq!((g.take_typed(id).as_deref(), g.take_typed(id)), (Some("5"), None));
        assert_eq!([3, 3, 4, 4].map(|tab| g.shows_other(id, tab)), [false, false, true, false]);
    }

    /// Texts are looked for in the order of the last frame, whatever came between them.
    #[test]
    fn a_text_is_never_taken_for_another() {
        let mut g = Gui::new(Text::shared(FixedWidth));
        let style = TextStyle::new(14.0);
        for (ppp, scale, texts) in [(1.0, 1.0, "abc"), (1.0, 1.0, "axbc"), (1.0, 1.0, "bc"), (1.0, 1.0, "bcbcc"), (2.0, 1.0, "bc"), (2.0, 1.5, "bc")] {
            g.text_scale = scale;
            g.begin(0.0, ppp, vec![]);
            for (i, c) in texts.char_indices() {
                let text = c.to_string().repeat(1 + c as usize % 7);
                let style = if i % 2 == 0 { style } else { style.mono() };
                let fresh = Text::shared(FixedWidth).borrow_mut().layout(&text, &style.scaled(scale), ppp);
                assert_eq!(g.layout_text(&text, &style).size, fresh.size, "{text} at {ppp}, {scale}");
            }
            g.end();
            assert_eq!(g.said.len(), texts.len());
        }
    }

    #[test]
    fn widget_state_maps_are_bounded_and_cache_releases() {
        let mut g = Gui::new(Text::shared(FixedWidth));
        for i in 0..(MAX_ANIMATIONS + 64) {
            g.begin(i as f64 * 0.01, 1.0, vec![]);
            g.animate(Id::new(("anim", i)), i % 2 == 0, 0.1);
            g.shows_other(Id::new(("shown", i)), i as u64);
            g.end();
        }
        assert!(g.animations.len() <= MAX_ANIMATIONS);
        assert!(g.kept.shown.len() <= MAX_WIDGET_STATES);

        g.begin(10.0, 1.0, vec![]);
        let _ = g.layout_text("hello", &TextStyle::new(14.0));
        g.interact(Id::new("btn"), square(0.0, 0.0, 20.0), Rect::ALL, Layer::MAIN, React::Click, true);
        g.end();
        assert!(!g.said.is_empty() && !g.before.is_empty());

        g.release_cache();
        assert!(g.shapes().items.is_empty());
        assert!(g.said.is_empty() && g.before.is_empty() && g.animations.is_empty());
        assert!(!g.only_moves(10.1, &[Event::PointerMoved(Hand::MOUSE, xy(5.0, 5.0))]));
    }
}
