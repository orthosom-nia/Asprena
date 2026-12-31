//! What the two hands do with their lasers, apart from where these point (see `deck`): when a
//! press begins and how it ends, what the surfaces are told, and which hand has the mouse.
//!
//! On the surfaces Asprena draws each hand has a pointer of its own. Windows and plugin screens
//! know one mouse, which one hand moves at a time.

use std::time::Instant;

use asprena_core::config::Hand;
use asprena_gui::{Button, Event, Hand as Pointing, Xy};

use crate::state::SurfaceId;

/// Movement less than this (pixels) is not told.
const STILL: f32 = 0.4;

/// A hand shakes by an angle, so from afar its laser strays further while it clicks. This much
/// (degrees) is no drag: about what the settings always allowed from 1 m …
const SHAKE: f32 = 1.2;
/// … and less in windows, where short drags choose letters.
const SHAKE_IN_WINDOW: f32 = 0.8;
/// Close up it is the hand's place that shakes, so there it is never less than this (pixels of
/// the PC's screen). For Asprena's own surfaces asprena-gui sees to that.
const LEAST_IN_WINDOW: f32 = 14.0;

/// How far a press may stray at `distance` (metres) and still be a click, where `per_metre`
/// points are 1 m wide.
pub fn slack(distance: f32, per_metre: f32) -> f32 {
    distance * SHAKE.to_radians().tan() * per_metre
}
/// The same in a window, in pixels of the PC's screen.
pub fn window_slack(distance: f32, per_metre: f32) -> f32 {
    (distance * SHAKE_IN_WINDOW.to_radians().tan() * per_metre).max(LEAST_IN_WINDOW)
}

pub fn other(h: Hand) -> Hand {
    match h {
        Hand::Left => Hand::Right,
        Hand::Right => Hand::Left,
    }
}

/// Where the last click in a window was. Windows takes a second click for a double click only
/// if it comes soon and within a few pixels (2 to each side, as a rule), and a hand strays
/// further between the two. So the cursor rests there until then, unless the laser clearly
/// moves on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rest {
    pub at: (i32, i32),
    /// How far (pixels) the laser may stray.
    pub slack: f32,
    pub until: Instant,
}

impl Rest {
    /// The laser points at `to` at the time `now`: does the cursor still rest?
    pub fn holds(&self, to: (i32, i32), now: Instant) -> bool {
        let (dx, dy) = ((to.0 - self.at.0) as f32, (to.1 - self.at.1) as f32);
        now < self.until && dx.hypot(dy) <= self.slack
    }
}

/// The pointer of a hand on Asprena's own surfaces.
pub fn pointer_of(h: Hand) -> Pointing {
    match h {
        Hand::Left => Pointing::Left,
        Hand::Right => Pointing::Right,
    }
}
pub fn hand_of(p: Pointing) -> Hand {
    match p {
        Pointing::Left => Hand::Left,
        Pointing::Right => Hand::Right,
    }
}

/// It is clicked with the mouse; else both hands can use it at once.
pub fn has_mouse(id: SurfaceId) -> bool {
    matches!(id, SurfaceId::Panel(_) | SurfaceId::Plugin(_))
}

/// Which hand has the mouse now: the one that came in first keeps it. The other takes it by
/// pressing, or when the first points at nothing that knows the mouse. `on` and `pressed`: left
/// and right, of what knows the mouse. `holding`: a button of the mouse is down.
pub fn mouse_hand(active: Hand, on: [bool; 2], pressed: [bool; 2], holding: bool) -> Hand {
    let (a, o) = (active as usize, other(active) as usize);
    if on[o] && (pressed[o] || (!holding && !on[a])) {
        other(active)
    } else {
        active
    }
}

/// What a hand does besides pointing.
#[derive(Clone, Copy, Debug)]
pub struct Does {
    pub edge: Edge,
    /// What the trigger is now, when it goes down.
    pub button: Button,
    /// In points.
    pub scroll: f32,
}

/// What there is to feel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Felt {
    pub entered: bool,
    pub pressed: bool,
}

/// One pointer on the surfaces that asprena-gui draws: what these were told of it.
#[derive(Debug, Default)]
pub struct Touch {
    /// The surface, and where on it, in its pixels.
    on: Option<(SurfaceId, Xy)>,
    held: Option<Button>,
}

impl Touch {
    pub fn is_on(&self, id: SurfaceId) -> bool {
        self.on.is_some_and(|(on, _)| on == id)
    }
    pub fn holds(&self) -> bool {
        self.held.is_some()
    }

    /// `to`: where it points now; None: at none of them, or it has no time for them (it holds a
    /// panel). What it holds on a surface that it leaves is cancelled there.
    pub fn go(&mut self, pointer: Pointing, to: Option<(SurfaceId, Xy)>, does: Does, mut send: impl FnMut(SurfaceId, Event)) -> Felt {
        let mut felt = Felt::default();
        if let Some((old, _)) = self.on.filter(|(old, _)| to.map(|t| t.0) != Some(*old)) {
            send(old, Event::PointerGone(pointer));
            (self.on, self.held) = (None, None);
        }
        let Some((id, pos)) = to else { return felt };
        felt.entered = self.on.is_none();
        if self.on.is_none_or(|(_, last)| last.far_from(pos) > STILL) {
            send(id, Event::PointerMoved(pointer, pos));
            self.on = Some((id, pos));
        }
        match does.edge {
            Edge::Down => {
                felt.pressed = true;
                self.held = Some(does.button);
                send(id, Event::PointerButton { hand: pointer, pos, button: does.button, pressed: true });
            }
            Edge::Up => {
                if let Some(button) = self.held.take() {
                    send(id, Event::PointerButton { hand: pointer, pos, button, pressed: false });
                }
            }
            Edge::Lost => self.cancel(pointer, &mut send),
            Edge::None => {}
        }
        if does.scroll != 0.0 {
            send(id, Event::Scroll(pointer, asprena_gui::xy(0.0, does.scroll)));
        }
        felt
    }

    /// The press ends, but was not let go.
    pub fn cancel(&mut self, pointer: Pointing, mut send: impl FnMut(SurfaceId, Event)) {
        if let (Some(_), Some((id, _))) = (self.held.take(), self.on) {
            send(id, Event::PointerCancelled(pointer));
        }
    }
}

/// What a trigger did since the last tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Edge {
    #[default]
    None,
    Down,
    Up,
    /// It was down, and now nobody knows. That is not letting go.
    Lost,
}

/// A press begins only when the trigger was seen up before. So one that is down already when the
/// controller comes back, or that lasts after its press was cancelled, presses nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Trigger {
    #[default]
    Unknown,
    Up,
    Down,
}

impl Trigger {
    /// `down`: None when the controller does not tell.
    pub fn update(&mut self, down: Option<bool>) -> Edge {
        let (now, edge) = match (*self, down) {
            (Self::Down, None) => (Self::Unknown, Edge::Lost),
            (_, None) => (Self::Unknown, Edge::None),
            (Self::Up, Some(true)) => (Self::Down, Edge::Down),
            (Self::Down, Some(false)) => (Self::Up, Edge::Up),
            (_, Some(false)) => (Self::Up, Edge::None),
            (same, Some(true)) => (same, Edge::None),
        };
        *self = now;
        edge
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_afar_a_press_may_stray_further() {
        // The settings: 1600 points on 1 m.
        let settings = |distance| slack(distance, 1600.0);
        assert!((33.0..34.0).contains(&settings(1.0)), "{}", settings(1.0));
        assert!((settings(3.0) / settings(1.0) - 3.0).abs() < 1e-3);
        // A window of 1920 pixels on 1.2 m.
        let window = |distance| window_slack(distance, 1920.0 / 1.2);
        assert_eq!(window(0.5), LEAST_IN_WINDOW);
        assert!((44.0..45.0).contains(&window(2.0)), "{}", window(2.0));
    }

    #[test]
    fn the_cursor_rests_after_a_click_for_the_second_one() {
        use std::time::Duration;
        let t = Instant::now();
        let ms = Duration::from_millis;
        let rest = Rest { at: (100, 100), slack: 14.0, until: t + ms(500) };
        assert!(rest.holds((100, 100), t));
        assert!(rest.holds((108, 92), t + ms(499)), "a shaking hand");
        assert!(!rest.holds((115, 100), t + ms(100)), "the laser moved on");
        assert!(!rest.holds((100, 100), t + ms(500)), "too late for a double click");
    }

    #[test]
    fn a_trigger_presses_only_after_it_was_seen_up() {
        let mut t = Trigger::default();
        let mut go = |down: Option<bool>| t.update(down);
        assert_eq!([Some(true), Some(true), Some(false)].map(&mut go), [Edge::None; 3], "down from the start");
        assert_eq!([Some(true), Some(true), Some(false), Some(false)].map(&mut go), [Edge::Down, Edge::None, Edge::Up, Edge::None]);
        // It drops out while it is held, and is down when it comes back.
        assert_eq!([Some(true), None, None, Some(true), Some(false)].map(&mut go), [Edge::Down, Edge::Lost, Edge::None, Edge::None, Edge::None]);
        assert_eq!([None, Some(false), Some(true)].map(&mut go), [Edge::None, Edge::None, Edge::Down]);
    }

    const AT: Xy = asprena_gui::xy(10.0, 20.0);
    const L: Pointing = Pointing::Left;

    fn button(pressed: bool) -> Event {
        Event::PointerButton { hand: L, pos: AT, button: Button::Primary, pressed }
    }
    /// What the surfaces are told.
    fn go(t: &mut Touch, on: Option<SurfaceId>, edge: Edge) -> Vec<(SurfaceId, Event)> {
        let mut sent = Vec::new();
        t.go(L, on.map(|id| (id, AT)), Does { edge, button: Button::Primary, scroll: 0.0 }, |id, e| sent.push((id, e)));
        sent
    }

    #[test]
    fn a_press_is_let_go_or_cancelled_but_never_both() {
        const K: SurfaceId = SurfaceId::Keyboard;
        const S: SurfaceId = SurfaceId::Settings;
        let mut t = Touch::default();
        assert_eq!(go(&mut t, Some(K), Edge::None), [(K, Event::PointerMoved(L, AT))]);
        assert_eq!(go(&mut t, Some(K), Edge::None), [], "a hand at rest tells nothing");
        assert_eq!(go(&mut t, Some(K), Edge::Down), [(K, button(true))]);
        assert_eq!(go(&mut t, Some(K), Edge::Up), [(K, button(false))]);
        // It leaves, for another surface or to grab something.
        for to in [Some(S), None] {
            go(&mut t, Some(K), Edge::None);
            go(&mut t, Some(K), Edge::Down);
            assert_eq!(go(&mut t, to, Edge::None)[0], (K, Event::PointerGone(L)));
            assert!(!t.holds());
            // The trigger is still down when it comes back, and then goes up.
            assert_eq!(go(&mut t, Some(K), Edge::None).last(), Some(&(K, Event::PointerMoved(L, AT))));
            assert_eq!(go(&mut t, Some(K), Edge::Up), []);
        }
        // It leaves in the moment it lets go.
        go(&mut t, Some(K), Edge::Down);
        assert_eq!(go(&mut t, None, Edge::Up), [(K, Event::PointerGone(L))]);
        go(&mut t, Some(K), Edge::None);
        go(&mut t, Some(K), Edge::Down);
        assert_eq!(go(&mut t, Some(K), Edge::Lost), [(K, Event::PointerCancelled(L))]);
        assert_eq!(go(&mut t, Some(K), Edge::Lost), []);
        // The other hand takes over.
        go(&mut t, Some(K), Edge::Down);
        let mut sent = Vec::new();
        (0..2).for_each(|_| t.cancel(L, |id, e| sent.push((id, e))));
        assert_eq!(sent, [(K, Event::PointerCancelled(L))]);
        assert_eq!(go(&mut t, Some(K), Edge::Up), []);
    }

    #[test]
    fn the_mouse_stays_with_the_hand_that_came_first() {
        use Hand::{Left, Right};
        let no = [false; 2];
        assert_eq!(mouse_hand(Right, [true, true], no, false), Right);
        assert_eq!(mouse_hand(Right, [true, true], [true, false], true), Left, "unless the other presses");
        assert_eq!(mouse_hand(Right, [true, false], no, false), Left, "or it went away, say to the settings");
        assert_eq!(mouse_hand(Right, [true, false], no, true), Right);
        assert_eq!(mouse_hand(Left, [false, false], [false, true], false), Left, "a press elsewhere is none of the mouse");
        assert_eq!(mouse_hand(Left, [true, true], [true, true], false), Right);
    }

    /// Whatever two hands do, each surface hears of presses and ends in turn, for each hand.
    #[test]
    fn no_press_is_told_twice_and_none_stays() {
        let mut seed = 3_u64;
        let mut next = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let (mut touches, mut triggers) = ([Touch::default(), Touch::default()], [Trigger::default(); 2]);
        let mut down = [None::<SurfaceId>; 2];
        let mut presses = 0;
        for _ in 0..20_000 {
            for (i, pointer) in Pointing::ALL.into_iter().enumerate() {
                let edge = triggers[i].update([Some(false), Some(true), Some(true), None][next(4) as usize]);
                let to = [Some(SurfaceId::Keyboard), Some(SurfaceId::Keyboard), Some(SurfaceId::Settings), None][next(4) as usize];
                let to = to.map(|id| (id, asprena_gui::xy(next(3) as f32, 0.0)));
                touches[i].go(pointer, to, Does { edge, button: Button::Primary, scroll: 0.0 }, |id, e| match e {
                    Event::PointerButton { hand, pressed, .. } => {
                        assert_eq!((hand, down[i]), (pointer, (!pressed).then_some(id)));
                        down[i] = pressed.then_some(id);
                        presses += u32::from(pressed);
                    }
                    Event::PointerGone(_) => {
                        assert!(down[i].is_none_or(|on| on == id));
                        down[i] = None;
                    }
                    Event::PointerCancelled(_) => assert_eq!(down[i].take(), Some(id)),
                    _ => {}
                });
                assert_eq!(touches[i].holds(), down[i].is_some());
            }
        }
        assert!(presses > 1000);
    }
}
