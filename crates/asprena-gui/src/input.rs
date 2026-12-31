//! What the user does: pointers, scrolling, keys. A surface has one [`Pointer`] for each hand.
//!
//! The pointer is a laser held in a shaking hand, and pulling the trigger moves it. So a press
//! that wanders a little is still a click however long it takes, a pointer that trembles on
//! the spot counts as resting.
//!
//! A press is either let go, which may click, or cancelled, which never does: the laser left the
//! surface, or whoever sends the events says so.

use crate::geom::{Xy};

/// A press that strays further than this (points) is no longer one on the spot. From afar the
/// same shaking moves the laser further: see `Gui::allow`.
const SLACK: f32 = 28.0;
/// Trembling within this distance is resting.
const TREMBLE: f32 = 10.0;
/// Clicks on the same spot, each this soon (seconds) after the one before, belong together.
const NEXT_CLICK: f64 = 0.4;
/// The speed is an average over about this long (seconds).
const SPEED_OVER: f64 = 0.04;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Button {
    Primary,
    Secondary,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    Enter,
    Escape,
    Tab,
    Space,
    /// Upper case.
    Letter(char),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// Whose pointer it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hand {
    Left,
    Right,
}

impl Hand {
    pub const ALL: [Self; 2] = [Self::Left, Self::Right];
    /// Where there is only one pointer, it is this one.
    pub const MOUSE: Self = Self::Right;

    pub fn other(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// Positions are in points.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    PointerMoved(Hand, Xy),
    PointerButton { hand: Hand, pos: Xy, button: Button, pressed: bool },
    /// The pointer left the surface. What it held is cancelled.
    PointerGone(Hand),
    /// The press that lasts is none any more: it clicks nothing and throws nothing. The button
    /// coming up after that means nothing.
    PointerCancelled(Hand),
    /// In points, by a stick: what is scrolled moves by just this. Positive y moves the
    /// contents down.
    Scroll(Hand, Xy),
    /// The same in the steps of the mouse's wheel, which are smoothed.
    Notch(Xy),
    Text(String),
    Key { key: Key, pressed: bool, modifiers: Modifiers },
    Copy,
    Cut,
    Paste(String),
}

impl Event {
    pub(crate) fn hand(&self) -> Option<Hand> {
        match self {
            Self::PointerMoved(hand, _) | Self::PointerButton { hand, .. } | Self::PointerGone(hand) | Self::PointerCancelled(hand) | Self::Scroll(hand, _) => Some(*hand),
            Self::Notch(_) => Some(Hand::MOUSE),
            _ => None,
        }
    }
}

/// What the first button does (see `Gui::acts`). Widgets know no other button.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Pressed(Xy),
    /// `strayed`: too far for a click.
    Released { at: Xy, strayed: bool },
    Cancelled,
}

#[derive(Clone, Copy, Debug)]
struct Press {
    at: Xy,
    strayed: bool,
}

#[derive(Clone, Debug)]
pub struct Pointer {
    time: f64,
    pos: Option<Xy>,
    /// Where it was in the last frame, and how long ago that is.
    before: Option<Xy>,
    passed: f64,
    acted_at: Option<Xy>,
    delta: Xy,
    down: [bool; 3],
    pressed: [bool; 3],
    press: Option<Press>,
    /// How far a press may stray.
    pub(crate) slack: f32,
    velocity: Xy,
    /// The last click: where, when and the how manieth of those that belong together.
    click: Option<(Xy, f64, u8)>,
    /// Where it rests and since when.
    rest: Option<(Xy, f64)>,
}

impl Default for Pointer {
    fn default() -> Self {
        Self {
            time: 0.0,
            pos: None,
            before: None,
            passed: 0.0,
            acted_at: None,
            delta: Xy::ZERO,
            down: [false; 3],
            pressed: [false; 3],
            press: None,
            slack: SLACK,
            velocity: Xy::ZERO,
            click: None,
            rest: None,
        }
    }
}

impl Pointer {
    /// Not less than up close.
    pub(crate) fn allow(&mut self, slack: f32) {
        self.slack = slack.max(SLACK);
    }
    /// A frame: `begin`, all events with `take`, `finish`.
    pub(crate) fn begin(&mut self, time: f64) {
        (self.passed, self.time) = (time - self.time, time);
        self.pressed = [false; 3];
        (self.before, self.acted_at) = (self.pos, self.pos);
    }
    pub(crate) fn take(&mut self, e: &Event) -> Option<Act> {
        match e {
            Event::PointerMoved(_, p) => self.go_to(*p),
            Event::PointerButton { pos, button, pressed, .. } => return self.turn(*pos, *button, *pressed),
            Event::PointerGone(_) => {
                // Not a move to wherever it comes back: no delta or speed across the gap,
                // even if it comes back in the same frame.
                (self.pos, self.rest, self.before, self.velocity) = (None, None, None, Xy::ZERO);
                return Some(self.cancel());
            }
            Event::PointerCancelled(_) => return Some(self.cancel()),
            _ => {}
        }
        None
    }
    pub(crate) fn finish(&mut self) {
        self.delta = self.before.zip(self.pos).map_or(Xy::ZERO, |(a, b)| b - a);
        if self.pos.is_none() {
            self.velocity = Xy::ZERO;
        } else if self.passed > 0.0 && self.passed as f32 > 0.0 {
            // Older movement counts less and less, the same at any frame rate.
            let new = 1.0 - (-self.passed / SPEED_OVER).exp() as f32;
            if new > 0.0 {
                self.velocity += (self.delta / self.passed as f32 - self.velocity) * new;
            }
            // A speed that is not a number would feed on itself for ever.
            if !self.velocity.x.is_finite() || !self.velocity.y.is_finite() {
                self.velocity = Xy::ZERO;
            }
        }
    }

    fn go_to(&mut self, p: Xy) {
        // A point that is not a place (NaN, endless) is no move at all, as in
        // the aiming: kept, it would never stray and would poison the speed.
        if !p.x.is_finite() || !p.y.is_finite() {
            return;
        }
        self.pos = Some(p);
        self.acted_at = Some(p);
        if let Some(press) = &mut self.press {
            press.strayed |= press.at.far_from(p) > self.slack;
        }
        if !self.rest.is_some_and(|(at, _)| at.far_from(p) <= TREMBLE) {
            self.rest = Some((p, self.time));
        }
    }

    fn cancel(&mut self) -> Act {
        // Gone or cancelled between clicks: they no longer belong together.
        (self.down, self.press, self.click) = ([false; 3], None, None);
        Act::Cancelled
    }

    fn turn(&mut self, p: Xy, button: Button, pressed: bool) -> Option<Act> {
        // Let go after it was cancelled: that has already been dealt with.
        if !pressed && !self.down[button as usize] {
            return None;
        }
        self.go_to(p);
        self.down[button as usize] = pressed;
        self.pressed[button as usize] |= pressed;
        if button != Button::Primary {
            return None;
        }
        if pressed {
            // Pressed nowhere: it cannot end as a click on the spot.
            let strayed = !p.x.is_finite() || !p.y.is_finite();
            self.press = Some(Press { at: p, strayed });
            return Some(Act::Pressed(p));
        }
        self.press.take().map(|Press { strayed, .. }| {
            // Let go nowhere is no click on the spot either.
            let strayed = strayed || !p.x.is_finite() || !p.y.is_finite();
            if strayed {
                // A drag between clicks breaks the run, as a cancel does.
                self.click = None;
            } else {
                let nth = match self.click {
                    Some((at, then, nth)) if self.time - then < NEXT_CLICK && at.far_from(p) <= self.slack => nth % 3 + 1,
                    _ => 1,
                };
                self.click = Some((p, self.time, nth));
            }
            Act::Released { at: p, strayed }
        })
    }

    /// Where it is; None when it is not on the surface.
    pub fn pos(&self) -> Option<Xy> {
        self.pos
    }
    /// Where it last was this frame, even if it left after that.
    pub fn acted_at(&self) -> Option<Xy> {
        self.acted_at
    }
    /// Movement since the last frame.
    pub fn delta(&self) -> Xy {
        self.delta
    }
    /// Points per second.
    pub fn velocity(&self) -> Xy {
        self.velocity
    }
    pub fn is_down(&self, button: Button) -> bool {
        self.down[button as usize]
    }
    /// Went down in this frame.
    pub fn pressed(&self, button: Button) -> bool {
        self.pressed[button as usize]
    }
    /// Whether the last click was a single (1), double or triple one.
    pub(crate) fn clicks(&self) -> u8 {
        self.click.map_or(0, |(.., nth)| nth)
    }
    /// The press that lasts has moved off its spot.
    pub(crate) fn strayed(&self) -> bool {
        self.press.is_some_and(|p| p.strayed)
    }
    /// It is about where it was since then.
    pub(crate) fn resting_since(&self) -> Option<f64> {
        self.rest.map(|(_, since)| since)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::xy;

    fn frame(p: &mut Pointer, time: f64, events: &[Event]) -> Vec<Act> {
        p.begin(time);
        let acts = events.iter().filter_map(|e| p.take(e)).collect();
        p.finish();
        acts
    }
    fn is_click(acts: &[Act]) -> bool {
        matches!(acts, [Act::Released { strayed: false, .. }])
    }
    fn button(x: f32, pressed: bool) -> Event {
        Event::PointerButton { hand: Hand::Left, pos: xy(x, 0.0), button: Button::Primary, pressed }
    }
    fn moved(x: f32) -> Event {
        Event::PointerMoved(Hand::Left, xy(x, 0.0))
    }

    #[test]
    fn a_trembling_press_is_a_click_and_a_wandering_one_is_not() {
        let mut p = Pointer::default();
        frame(&mut p, 0.0, &[moved(50.0), button(50.0, true)]);
        for i in 0..400 {
            frame(&mut p, f64::from(i) * 0.011, &[moved(50.0 + 20.0 * (i as f32).sin())]);
        }
        let acts = frame(&mut p, 5.0, &[button(60.0, false)]);
        assert!(is_click(&acts), "however long it took");
        // Back on its spot, it was away all the same.
        frame(&mut p, 6.0, &[button(50.0, true), moved(90.0), moved(50.0)]);
        assert!(p.strayed());
        assert!(!is_click(&frame(&mut p, 6.1, &[button(50.0, false)])));
    }

    #[test]
    fn a_cancelled_press_is_no_click() {
        let mut p = Pointer::default();
        frame(&mut p, 0.0, &[button(5.0, true)]);
        let acts = frame(&mut p, 0.1, &[Event::PointerGone(Hand::Left), button(5.0, false)]);
        assert_eq!((acts.as_slice(), p.pos(), p.is_down(Button::Primary)), (&[Act::Cancelled][..], None, false));
        frame(&mut p, 0.2, &[button(5.0, true)]);
        let acts = frame(&mut p, 0.3, &[Event::PointerCancelled(Hand::Left), moved(7.0), button(7.0, false)]);
        assert_eq!((acts.as_slice(), p.pos(), p.is_down(Button::Primary)), (&[Act::Cancelled][..], Some(xy(7.0, 0.0)), false));
    }

    #[test]
    fn clicks_that_belong_together_are_counted() {
        let mut p = Pointer::default();
        fn nth(p: &mut Pointer, time: f64, x: f32) -> u8 {
            frame(p, time, &[button(x, true), button(x, false)]);
            p.clicks()
        }
        let got = [nth(&mut p, 1.0, 5.0), nth(&mut p, 1.3, 9.0), nth(&mut p, 1.6, 5.0), nth(&mut p, 1.9, 5.0), nth(&mut p, 2.0, 80.0), nth(&mut p, 3.0, 80.0)];
        assert_eq!(got, [1, 2, 3, 1, 1, 1]);
        // A drag, a disappearance or a cancel between clicks breaks the run.
        assert_eq!(nth(&mut p, 3.2, 80.0), 2);
        frame(&mut p, 3.3, &[button(80.0, true), moved(200.0), button(200.0, false)]);
        assert_eq!(nth(&mut p, 3.4, 80.0), 1);
        assert_eq!(nth(&mut p, 3.5, 80.0), 2);
        frame(&mut p, 3.6, &[Event::PointerGone(Hand::Left)]);
        assert_eq!(nth(&mut p, 3.7, 80.0), 1);
        assert_eq!(nth(&mut p, 3.8, 80.0), 2);
        frame(&mut p, 3.9, &[Event::PointerCancelled(Hand::Left)]);
        assert_eq!(nth(&mut p, 4.0, 80.0), 1);
    }

    #[test]
    fn a_trembling_pointer_rests() {
        let mut p = Pointer::default();
        for i in 0..100 {
            frame(&mut p, f64::from(i) * 0.01, &[moved(50.0 + 6.0 * (i as f32).sin())]);
        }
        assert_eq!(p.resting_since(), Some(0.0));
        frame(&mut p, 1.0, &[moved(90.0)]);
        assert_eq!(p.resting_since(), Some(1.0));
    }

    #[test]
    fn the_speed_does_not_depend_on_the_frame_rate() {
        for fps in [30.0, 90.0, 240.0] {
            let mut p = Pointer::default();
            frame(&mut p, 0.0, &[moved(0.0)]);
            for i in 1..=(fps as i32) {
                let t = f64::from(i) / fps;
                frame(&mut p, t, &[moved(500.0 * t as f32)]);
            }
            assert!((p.velocity().x - 500.0).abs() < 1.0, "{fps}: {:?}", p.velocity());
            frame(&mut p, 1.5, &[]);
            assert!(p.velocity().x.abs() < 1.0, "held still before it was let go");
        }
    }

    #[test]
    fn a_point_that_is_not_a_place_moves_nothing() {
        let mut p = Pointer::default();
        frame(&mut p, 0.0, &[moved(50.0), button(50.0, true)]);
        // Nowhere is not away from the spot, and the speed stays a number.
        frame(&mut p, 0.1, &[Event::PointerMoved(Hand::Left, xy(f32::NAN, 0.0)), Event::PointerMoved(Hand::Left, xy(f32::INFINITY, 0.0))]);
        assert_eq!(p.pos(), Some(xy(50.0, 0.0)));
        assert!(!p.strayed() && p.velocity().x.is_finite());
        assert!(is_click(&frame(&mut p, 0.2, &[button(52.0, false)])));
        // Pressed nowhere, let go on the spot: still no click.
        frame(&mut p, 1.0, &[Event::PointerButton { hand: Hand::Left, pos: xy(f32::NAN, f32::NAN), button: Button::Primary, pressed: true }]);
        assert!(p.strayed());
        assert!(!is_click(&frame(&mut p, 1.1, &[button(50.0, false)])));
        // Pressed on the spot, let go nowhere: no click, and no poisoned record.
        frame(&mut p, 2.0, &[button(50.0, true)]);
        let acts = frame(&mut p, 2.1, &[Event::PointerButton { hand: Hand::Left, pos: xy(f32::NAN, 0.0), button: Button::Primary, pressed: false }]);
        assert!(!is_click(&acts));
        frame(&mut p, 2.2, &[button(50.0, true), button(50.0, false)]);
        assert_eq!(p.clicks(), 1);
    }

    #[test]
    fn coming_back_elsewhere_is_no_jump() {
        let mut p = Pointer::default();
        frame(&mut p, 0.0, &[moved(10.0)]);
        frame(&mut p, 0.1, &[moved(110.0)]);
        assert!(p.velocity().x > 0.0, "it was moving");
        frame(&mut p, 0.2, &[Event::PointerGone(Hand::Left), moved(200.0)]);
        assert_eq!((p.delta(), p.velocity()), (Xy::ZERO, Xy::ZERO));
    }
}
