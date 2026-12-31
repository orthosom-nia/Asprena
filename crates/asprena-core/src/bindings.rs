//! Controller bindings written as a sequence of steps.
//!
//! A step is one control pressed (or touched), maybe while other controls are held, maybe
//! kept down for some seconds. Steps follow each other within a time limit. One step is a
//! plain press; the same button three times is a triple press; a step with `~1` is a long
//! press; `left/grip+right/a` is right A while holding left grip; different buttons in a
//! row make a combo. There is no limit on the number of steps or held controls.
//!
//! Text form (plugin-bindings.toml and the settings page):
//! ```text
//! binding := step (" > " ["@" secs " "] step)*     "@secs": time since the previous step (default 0.5)
//! step    := (control "+")* control ["~" secs]      controls before the last must be held; "~": keep pressed
//! control := hand "/" button [":touch"]
//! hand    := left | right
//! button  := trigger | grip | a | b | x | y | stick | up | down | left | right
//! ```
//! `a`/`x` are the lower face button and `b`/`y` the upper one on either hand. `up`..`right`
//! are the stick pushed that way. Example: `right/b > right/b > right/b` (triple press),
//! `left/x~1` (held a second), `right/up > @0.6 right/down`.
//!
//! A binding goes down when its last step is done (pressed, or kept pressed long enough)
//! and up when that control is let go. A shorter binding is not delayed by a longer one
//! that starts the same way: both fire when their steps are done.

use std::fmt;

/// Seconds allowed between steps when the text does not say.
pub const DEFAULT_WITHIN: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Hand {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Button {
    Trigger,
    Grip,
    /// A (right) / X (left).
    Primary,
    /// B (right) / Y (left).
    Secondary,
    /// The stick pressed in.
    Stick,
    StickUp,
    StickDown,
    StickLeft,
    StickRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Control {
    pub hand: Hand,
    pub button: Button,
    /// Touched rather than pressed.
    pub touch: bool,
}

impl Control {
    pub const fn press(hand: Hand, button: Button) -> Control {
        Control { hand, button, touch: false }
    }

    pub fn parse(s: &str) -> Option<Control> {
        let (rest, touch) = match s.strip_suffix(":touch") {
            Some(r) => (r, true),
            None => (s, false),
        };
        let (h, b) = rest.split_once('/')?;
        let hand = match h {
            "left" => Hand::Left,
            "right" => Hand::Right,
            _ => return None,
        };
        let button = match b {
            "trigger" => Button::Trigger,
            "grip" => Button::Grip,
            "a" | "x" | "primary" => Button::Primary,
            "b" | "y" | "secondary" => Button::Secondary,
            "stick" => Button::Stick,
            "up" => Button::StickUp,
            "down" => Button::StickDown,
            "left" => Button::StickLeft,
            "right" => Button::StickRight,
            _ => return None,
        };
        Some(Control { hand, button, touch })
    }
}

impl fmt::Display for Control {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let left = self.hand == Hand::Left;
        let b = match self.button {
            Button::Trigger => "trigger",
            Button::Grip => "grip",
            Button::Primary if left => "x",
            Button::Primary => "a",
            Button::Secondary if left => "y",
            Button::Secondary => "b",
            Button::Stick => "stick",
            Button::StickUp => "up",
            Button::StickDown => "down",
            Button::StickLeft => "left",
            Button::StickRight => "right",
        };
        write!(f, "{}/{b}{}", if left { "left" } else { "right" }, if self.touch { ":touch" } else { "" })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub control: Control,
    /// Held down the whole step (pressed before `control`).
    pub with: Vec<Control>,
    /// Seconds `control` must stay pressed; 0 = done when pressed.
    pub hold: f32,
    /// Seconds allowed since the previous step was done (unused for the first step).
    pub within: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub steps: Vec<Step>,
}

fn secs(s: &str) -> Option<f32> {
    let v: f32 = s.parse().ok()?;
    // Normalise -0 to 0 so Display never prints "@-0" / "~-0".
    (v.is_finite() && v >= 0.0).then_some(if v == 0.0 { 0.0 } else { v })
}

impl Binding {
    pub fn parse(text: &str) -> Option<Binding> {
        let mut steps = Vec::new();
        for part in text.split('>') {
            let mut part = part.trim();
            let mut within = DEFAULT_WITHIN;
            if let Some(rest) = part.strip_prefix('@') {
                let (t, rest) = rest.split_once(char::is_whitespace)?;
                within = secs(t)?;
                part = rest.trim();
            }
            let (controls, hold) = match part.split_once('~') {
                Some((c, h)) => (c, secs(h.trim())?),
                None => (part, 0.0),
            };
            let mut list = controls.split('+').map(|c| Control::parse(c.trim())).collect::<Option<Vec<_>>>()?;
            let control = list.pop()?;
            // No control twice in a step, held ones included: a duplicated
            // held control would make same_shape miss the plain form.
            if list.contains(&control)
                || list.iter().enumerate().any(|(i, c)| list[..i].contains(c))
            {
                return None;
            }
            steps.push(Step { control, with: list, hold, within });
        }
        if steps.is_empty() || text.trim_start().starts_with('@') {
            return None;
        }
        Some(Binding { steps })
    }

    /// A plugin's default binding: this text form, or the short one of the plugin header
    /// (`right/b/double`, `left/x/long`; double = twice within 0.4 s, long = held 0.6 s).
    pub fn parse_hint(text: &str) -> Option<Binding> {
        let text = text.trim();
        if let Some(b) = Binding::parse(text) {
            return Some(b);
        }
        let (control, gesture) = text.rsplit_once('/')?;
        let c = Control::parse(control)?;
        let step = |hold, within| Step { control: c, with: Vec::new(), hold, within };
        match gesture {
            "double" => Some(Binding { steps: vec![step(0.0, DEFAULT_WITHIN), step(0.0, 0.4)] }),
            "long" => Some(Binding { steps: vec![step(0.6, DEFAULT_WITHIN)] }),
            _ => None,
        }
    }

    /// What the app already does with the controllers. A plugin's *default* binding may
    /// not be one of these (see [`BindingFile::resolve`]), and the settings page refuses
    /// them too; but a binding the user wrote into plugin-bindings.toml by hand is taken
    /// as a deliberate override and is honoured even when it matches a reserved shape
    /// (both the built-in gesture and the user's binding then fire).
    /// Trigger clicks, grip grabs, left X twice shows/hides, X touched and the right stick
    /// pressed twice opens the keyboard.
    pub fn reserved() -> Vec<Binding> {
        [
            "left/trigger",
            "right/trigger",
            "left/grip",
            "right/grip",
            "left/x > left/x",
            "left/x:touch+right/stick > left/x:touch+right/stick",
        ]
        .iter()
        .map(|t| Binding::parse(t).unwrap())
        .collect()
    }

    /// Same steps and controls, whatever the times.
    pub fn same_shape(&self, other: &Binding) -> bool {
        self.steps.len() == other.steps.len()
            && self.steps.iter().zip(&other.steps).all(|(a, b)| {
                let (mut wa, mut wb) = (a.with.clone(), b.with.clone());
                wa.sort();
                wb.sort();
                a.control == b.control && wa == wb && (a.hold > 0.0) == (b.hold > 0.0)
            })
    }

    /// Up, up, down, down, left, right, left, right on the left stick, then right B, A
    /// (the stick under the left thumb like a pad's cross, the buttons under the right).
    /// This shape is deliberately not reserved: a plugin binding of the same shape is
    /// allowed, and entering the sequence then fires both.
    pub fn konami() -> Binding {
        Binding::parse(
            "left/up > @0.6 left/up > @0.6 left/down > @0.6 left/down > @0.6 left/left > @0.6 left/right \
             > @0.6 left/left > @0.6 left/right > @0.6 right/b > @0.6 right/a",
        )
        .unwrap()
    }
}

impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for (i, s) in self.steps.iter().enumerate() {
            if i > 0 {
                f.write_str(" > ")?;
                if s.within != DEFAULT_WITHIN {
                    write!(f, "@{} ", s.within)?;
                }
            }
            for w in &s.with {
                write!(f, "{w}+")?;
            }
            write!(f, "{}", s.control)?;
            if s.hold > 0.0 {
                write!(f, "~{}", s.hold)?;
            }
        }
        Ok(())
    }
}

/// Where one binding is in its steps.
#[derive(Clone, Debug, Default)]
struct Progress {
    /// Steps done.
    done: usize,
    /// When the last step was done.
    done_at: f64,
    /// The current step's control went down at this time (waiting for its hold).
    pressed_at: Option<f64>,
    /// The binding fired and waits for its last control to be let go.
    active: bool,
}

/// Turns control changes into bindings going down and up.
pub struct Matcher<T> {
    entries: Vec<(Binding, T, Progress)>,
    held: Vec<Control>,
}

impl<T: Clone> Default for Matcher<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone> Matcher<T> {
    pub fn new() -> Self {
        Matcher { entries: Vec::new(), held: Vec::new() }
    }

    pub fn add(&mut self, binding: Binding, target: T) {
        // parse never makes one, but the fields are pub: an empty binding
        // has no step to press, so it simply never fires.
        if binding.steps.is_empty() {
            return;
        }
        self.entries.push((binding, target, Progress::default()));
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.held.clear();
    }

    /// A control went down or up at `now` (seconds). Returns the bindings that went down
    /// (true) or up (false).
    pub fn input(&mut self, c: Control, down: bool, now: f64) -> Vec<(T, bool)> {
        let mut out = self.tick(now);
        if down {
            if self.held.contains(&c) {
                return out;
            }
            self.held.push(c);
        } else {
            self.held.retain(|h| *h != c);
        }
        for (b, t, p) in &mut self.entries {
            if down {
                if press(b, p, c, now, &self.held) {
                    out.push((t.clone(), true));
                }
            } else {
                if p.active && b.steps.last().is_some_and(|s| s.control == c) {
                    *p = Progress::default();
                    out.push((t.clone(), false));
                    continue;
                }
                if p.active {
                    continue;
                }
                let step = &b.steps[p.done.min(b.steps.len() - 1)];
                if p.pressed_at.is_some() && (step.control == c || step.with.contains(&c)) {
                    // Let go before the hold was over.
                    *p = Progress::default();
                }
            }
        }
        out
    }

    /// Time passing: holds that are over, and steps that came too late.
    pub fn tick(&mut self, now: f64) -> Vec<(T, bool)> {
        let mut out = Vec::new();
        for (b, t, p) in &mut self.entries {
            if p.active {
                continue;
            }
            if let Some(at) = p.pressed_at {
                let step = &b.steps[p.done];
                if now - at >= step.hold as f64 {
                    p.pressed_at = None;
                    p.done += 1;
                    p.done_at = at + step.hold as f64;
                    if p.done == b.steps.len() {
                        p.active = true;
                        out.push((t.clone(), true));
                    }
                }
            } else if p.done > 0 && p.done < b.steps.len() && now - p.done_at > b.steps[p.done].within as f64 {
                *p = Progress::default();
            }
        }
        out
    }
}

/// Moves a binding along for a control going down. True when this press finished it.
fn press(b: &Binding, p: &mut Progress, c: Control, now: f64, held: &[Control]) -> bool {
    if p.active {
        return false;
    }
    let started = p.done > 0 || p.pressed_at.is_some();
    if p.pressed_at.is_some() {
        // Another press during a hold: only the step's own held controls may come down.
        if b.steps[p.done].with.contains(&c) || c.touch != b.steps[p.done].control.touch {
            return false;
        }
        *p = Progress::default();
    } else if started {
        let step = &b.steps[p.done];
        if c.touch != step.control.touch || step.with.contains(&c) {
            // Touches don't break a press binding; holding the next step's controls is fine.
            return false;
        }
        if step.control == c && now - p.done_at <= step.within as f64 && step.with.iter().all(|w| held.contains(w)) {
            return start_step(b, p, now);
        }
        *p = Progress::default();
    }
    // Not started (or just broken): maybe this press is the first step.
    let first = &b.steps[0];
    first.control == c && first.with.iter().all(|w| held.contains(w)) && start_step(b, p, now)
}

fn start_step(b: &Binding, p: &mut Progress, now: f64) -> bool {
    let step = &b.steps[p.done];
    if step.hold > 0.0 {
        p.pressed_at = Some(now);
        return false;
    }
    p.done += 1;
    p.done_at = now;
    p.active = p.done == b.steps.len();
    p.active
}

/// Makes a binding from what the user presses (the settings page's "record"). Touches are
/// not recorded (pressing a button touches it first); write `:touch` by hand. A control
/// pressed while others are held gets them as held controls. Kept down 0.4 s or more: a
/// hold, to 0.1 s. The time allowed between steps is the time taken times 1.5, at least
/// the default. Done 1.5 s after everything is let go.
pub struct Recorder {
    /// Waits until nothing is held (the press that started the recording).
    armed: bool,
    steps: Vec<Step>,
    /// The step being pressed: control, when, held controls.
    current: Option<(Control, f64, Vec<Control>)>,
    last_done: f64,
    last_event: f64,
    held: Vec<Control>,
}

impl Recorder {
    /// `held`: the controls down when recording starts (not recorded).
    pub fn new(held: &[Control], now: f64) -> Recorder {
        let held: Vec<Control> = held.iter().filter(|c| !c.touch).copied().collect();
        Recorder { armed: held.is_empty(), steps: Vec::new(), current: None, last_done: 0.0, last_event: now, held }
    }

    pub fn input(&mut self, c: Control, down: bool, now: f64) {
        if c.touch {
            return;
        }
        if down {
            if self.held.contains(&c) {
                // A repeated down (like Matcher) must not restart the step's clock.
                return;
            }
            self.held.push(c);
        } else {
            self.held.retain(|h| *h != c);
        }
        if !self.armed {
            self.armed = self.held.is_empty();
            return;
        }
        self.last_event = now;
        if down {
            let with: Vec<Control> = self.held.iter().filter(|h| **h != c).copied().collect();
            self.current = Some((c, now, with));
        } else if let Some((control, start, with)) = self.current.take() {
            if control != c {
                // A held control let go first: the step still ends with its own control.
                self.current = Some((control, start, with));
                return;
            }
            // EPS: a nominal 0.4 s hold (1.0 -> 1.4) subtracts to a hair
            // under 0.4 in f64 and would record as a tap; likewise the
            // 0.1 rounding. Far below any clock resolution.
            const EPS: f64 = 1e-9;
            let held_for = now - start;
            let hold = if held_for >= 0.4 - EPS {
                (((held_for + EPS) * 10.0).floor() / 10.0) as f32
            } else {
                0.0
            };
            let within = if self.steps.is_empty() {
                DEFAULT_WITHIN
            } else {
                let gap = (start - self.last_done) * 1.5;
                ((((gap - EPS) * 10.0).ceil() / 10.0) as f32).max(DEFAULT_WITHIN)
            };
            self.steps.push(Step { control, with, hold, within });
            self.last_done = start + hold as f64;
        }
    }

    /// What was recorded so far.
    pub fn binding(&self) -> Option<Binding> {
        (!self.steps.is_empty()).then(|| Binding { steps: self.steps.clone() })
    }

    /// The finished binding, once nothing has been pressed for 1.5 s.
    pub fn finished(&self, now: f64) -> Option<Binding> {
        if self.armed && self.current.is_none() && self.held.is_empty() && now - self.last_event >= 1.5 - 1e-9 {
            self.binding()
        } else {
            None
        }
    }
}

/// Turns a stick position into up/down/left/right presses. A direction goes down past
/// 0.7 and up below 0.5, so a stick resting near the edge does not flicker.
#[derive(Default)]
pub struct StickDirs {
    down: Option<Button>,
}

impl StickDirs {
    /// The direction held now, if any.
    pub fn direction(&self) -> Option<Button> {
        self.down
    }

    /// Returns the direction let go and the direction pressed, if any changed.
    pub fn update(&mut self, x: f32, y: f32) -> (Option<Button>, Option<Button>) {
        let len = (x * x + y * y).sqrt();
        let dir = if x.abs() > y.abs() {
            if x > 0.0 { Button::StickRight } else { Button::StickLeft }
        } else if y > 0.0 {
            Button::StickUp
        } else {
            Button::StickDown
        };
        match self.down {
            Some(d) if len < 0.5 => {
                self.down = None;
                (Some(d), None)
            }
            Some(d) if len >= 0.7 && d != dir => {
                self.down = Some(dir);
                (Some(d), Some(dir))
            }
            None if len >= 0.7 => {
                self.down = Some(dir);
                (None, Some(dir))
            }
            _ => (None, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(s: &str) -> Control {
        Control::parse(s).unwrap()
    }

    /// Runs "control down/up at time" events; returns the fired (target, down) list with times.
    fn run(bindings: &[(&str, &'static str)], events: &[(&str, bool, f64)]) -> Vec<(&'static str, bool, f64)> {
        let mut m = Matcher::new();
        for (b, t) in bindings {
            m.add(Binding::parse(b).unwrap_or_else(|| panic!("{b}")), *t);
        }
        let mut out = Vec::new();
        for (ctl, down, at) in events {
            out.extend(m.input(c(ctl), *down, *at).into_iter().map(|(t, d)| (t, d, *at)));
        }
        out
    }

    fn taps(ctl: &'static str, times: &[f64]) -> Vec<(&'static str, bool, f64)> {
        times.iter().flat_map(|&t| [(ctl, true, t), (ctl, false, t + 0.05)]).collect()
    }

    #[test]
    fn text_round_trips() {
        for t in [
            "right/a",
            "left/x~1",
            "left/grip+right/trigger+right/a > @0.8 right/b:touch~0.25",
            "right/up > right/down",
        ] {
            assert_eq!(Binding::parse(t).unwrap().to_string(), t);
        }
        assert_eq!(Binding::parse("left/a").unwrap().to_string(), "left/x", "letters name the hand's button");
        for bad in ["", "right", "up/a", "right/a~-1", "@0.5 right/a", "right/a+right/a", "left/grip+left/grip+right/a", "right/a >", "right/z"] {
            assert!(Binding::parse(bad).is_none(), "{bad}");
        }
        assert_eq!(Binding::konami().steps.len(), 10);
    }

    #[test]
    fn an_empty_binding_never_fires_and_never_panics() {
        let mut m: Matcher<&str> = Matcher::new();
        m.add(Binding { steps: Vec::new() }, "empty");
        assert!(m.input(c("right/a"), true, 0.0).is_empty());
        assert!(m.input(c("right/a"), false, 0.1).is_empty());
        assert!(m.tick(10.0).is_empty());
    }

    #[test]
    fn single_double_triple() {
        let b = [("right/b", "one"), ("right/b > right/b", "two"), ("right/b > right/b > right/b", "three")];
        let fired = run(&b, &taps("right/b", &[0.0, 0.3, 0.6]));
        let downs: Vec<_> = fired.iter().filter(|f| f.1).map(|f| (f.0, f.2)).collect();
        assert_eq!(downs, [("one", 0.0), ("one", 0.3), ("two", 0.3), ("one", 0.6), ("three", 0.6)]);
        // After firing, "two" starts over: the third press is its first again.
        // Each goes up when the button is let go.
        assert!(fired.contains(&("three", false, 0.65)));
        // Too slow: no double.
        let fired = run(&b, &taps("right/b", &[0.0, 0.7]));
        assert!(!fired.iter().any(|f| f.0 == "two"));
    }

    #[test]
    fn long_press_fires_after_its_time() {
        let mut m = Matcher::new();
        m.add(Binding::parse("left/x~1").unwrap(), "long");
        assert!(m.input(c("left/x"), true, 0.0).is_empty());
        assert!(m.tick(0.9).is_empty());
        assert_eq!(m.tick(1.0), [("long", true)]);
        assert_eq!(m.input(c("left/x"), false, 1.5), [("long", false)]);
        // Let go early: nothing.
        assert!(m.input(c("left/x"), true, 2.0).is_empty());
        assert!(m.input(c("left/x"), false, 2.5).is_empty());
        assert!(m.tick(3.5).is_empty());
    }

    #[test]
    fn held_controls() {
        let b = [("left/grip+right/trigger+right/a", "chord")];
        // Both held first: fires.
        let ok = run(&b, &[("left/grip", true, 0.0), ("right/trigger", true, 0.1), ("right/a", true, 0.2)]);
        assert_eq!(ok, [("chord", true, 0.2)]);
        // One missing: nothing.
        assert!(run(&b, &[("left/grip", true, 0.0), ("right/a", true, 0.2)]).is_empty());
        // Pressed after the button: nothing (order matters: held first).
        assert!(run(&b, &[("right/a", true, 0.0), ("left/grip", true, 0.1), ("right/trigger", true, 0.2)]).is_empty());
    }

    #[test]
    fn combos_break_on_other_presses_and_ignore_touches() {
        let b = [("right/a > right/b", "ab")];
        let ok = run(&b, &[("right/a", true, 0.0), ("right/a", false, 0.1), ("right/b:touch", true, 0.2), ("right/b", true, 0.3)]);
        assert_eq!(ok, [("ab", true, 0.3)]);
        let broken = run(&b, &[("right/a", true, 0.0), ("right/a", false, 0.1), ("left/trigger", true, 0.2), ("right/b", true, 0.3)]);
        assert!(broken.is_empty());
        // A wrong press that is itself the first step starts again from it.
        let again = run(&b, &[("right/a", true, 0.0), ("right/a", false, 0.1), ("right/a", true, 0.2), ("right/b", true, 0.3)]);
        assert_eq!(again, [("ab", true, 0.3)]);
    }

    #[test]
    fn konami() {
        let mut m: Matcher<&'static str> = Matcher::new();
        m.add(Binding::konami(), "konami");
        let mut sticks = StickDirs::default();
        let mut t = 0.0;
        let mut fired = Vec::new();
        let mut feed = |m: &mut Matcher<&'static str>, ctl: Control, down: bool, t: f64| fired.extend(m.input(ctl, down, t));
        for (x, y) in [(0.0, 1.0), (0.0, 1.0), (0.0, -1.0), (0.0, -1.0), (-1.0, 0.0), (1.0, 0.0), (-1.0, 0.0), (1.0, 0.0)] {
            for (sx, sy) in [(x, y), (0.0, 0.0)] {
                let (up, down) = sticks.update(sx, sy);
                for (b, d) in [(up, false), (down, true)] {
                    if let Some(b) = b {
                        feed(&mut m, Control::press(Hand::Left, b), d, t);
                    }
                }
                t += 0.15;
            }
        }
        for b in ["right/b", "right/a"] {
            feed(&mut m, c(b), true, t);
            feed(&mut m, c(b), false, t + 0.1);
            t += 0.3;
        }
        assert_eq!(fired, [("konami", true), ("konami", false)]);
        // A pause too long in the middle: nothing.
        let mut m2 = Matcher::new();
        m2.add(Binding::konami(), "konami");
        assert!(m2.input(c("left/up"), true, 0.0).is_empty());
        m2.input(c("left/up"), false, 0.1);
        m2.input(c("left/up"), true, 1.0);
        assert!(m2.tick(1.0).is_empty());
        // The right stick no longer counts.
        let mut m3: Matcher<&'static str> = Matcher::new();
        m3.add(Binding::konami(), "konami");
        let mut out = Vec::new();
        let mut t = 0.0;
        for b in ["up", "up", "down", "down", "left", "right", "left", "right"] {
            out.extend(m3.input(c(&format!("right/{b}")), true, t));
            out.extend(m3.input(c(&format!("right/{b}")), false, t + 0.1));
            t += 0.3;
        }
        for b in ["right/b", "right/a"] {
            out.extend(m3.input(c(b), true, t));
            out.extend(m3.input(c(b), false, t + 0.1));
            t += 0.3;
        }
        assert!(out.is_empty());
    }

    #[test]
    fn stick_directions_have_a_dead_band() {
        let mut s = StickDirs::default();
        assert_eq!(s.update(0.0, 0.6), (None, None));
        assert_eq!(s.update(0.0, 0.8), (None, Some(Button::StickUp)));
        assert_eq!(s.update(0.0, 0.6), (None, None), "still up between 0.5 and 0.7");
        assert_eq!(s.update(0.8, 0.0), (Some(Button::StickUp), Some(Button::StickRight)));
        assert_eq!(s.update(0.1, 0.0), (Some(Button::StickRight), None));
    }
}

/// (Not `bindings.toml`: an earlier app used that name for another table.)
/// The user's binding table, `plugin-bindings.toml` in the config folder:
/// ```toml
/// unbound = ["plugin:wrist.menu/other"]     # left without a binding on purpose
/// [bindings]
/// "plugin:wrist.menu/toggle" = "right/b > right/b"
/// ```
/// Plugin actions in neither list get their plugin's default binding, when it is free.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct BindingFile {
    pub unbound: Vec<String>,
    pub bindings: std::collections::BTreeMap<String, String>,
}

impl BindingFile {
    /// An empty table when the file does not exist or cannot be read (logged).
    pub fn load(path: &std::path::Path) -> BindingFile {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).unwrap_or_else(|e| {
                log::warn!("{}: {e}", path.display());
                // Keep the unreadable file: the next save would replace it.
                let stamp = crate::time::LocalTime::now().format("%Y%m%d-%H%M%S");
                let _ = std::fs::rename(path, path.with_extension(format!("toml.unreadable-{stamp}")));
                BindingFile::default()
            }),
            Err(_) => BindingFile::default(),
        }
    }

    /// `reject_linked` is passed while elevated (safefs.rs).
    pub fn save(&self, path: &std::path::Path, reject_linked: bool) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::safefs::write_replace_guarded(path, text.as_bytes(), reject_linked)
    }

    /// The bindings in effect for these actions (target, display name, plugin's default).
    /// Returns (target, binding) pairs, and the targets whose default was refused because
    /// it is taken or not understood. A user-written binding is honoured as written --
    /// including a reserved shape, which is a deliberate override (see
    /// [`Binding::reserved`]); one that does not parse is dropped with a warning and
    /// also suppresses the default, since the user clearly meant to set something.
    pub fn resolve<'a>(&self, actions: impl IntoIterator<Item = (&'a str, &'a str)>) -> (Vec<(String, Binding)>, Vec<String>) {
        let reserved = Binding::reserved();
        let mut out: Vec<(String, Binding)> = Vec::new();
        let mut refused = Vec::new();
        let actions: Vec<_> = actions.into_iter().collect();
        // The user's own first, so a default never takes their binding.
        for (target, _) in &actions {
            if let Some(text) = self.bindings.get(*target) {
                match Binding::parse(text) {
                    Some(b) => out.push((target.to_string(), b)),
                    None => log::warn!("binding for {target} does not parse, ignored: {text:?}"),
                }
            }
        }
        for (target, hint) in &actions {
            if self.bindings.contains_key(*target) || self.unbound.iter().any(|u| u == target) || hint.trim().is_empty() {
                continue;
            }
            match Binding::parse_hint(hint) {
                Some(b) if !reserved.iter().chain(out.iter().map(|o| &o.1)).any(|r| r.same_shape(&b)) => {
                    out.push((target.to_string(), b))
                }
                _ => refused.push(target.to_string()),
            }
        }
        (out, refused)
    }
}

#[cfg(test)]
mod file_tests {
    use super::*;

    #[test]
    fn hints_and_defaults() {
        assert_eq!(Binding::parse_hint("right/b/double").unwrap().to_string(), "right/b > @0.4 right/b");
        assert_eq!(Binding::parse_hint("left/primary/long").unwrap().to_string(), "left/x~0.6");
        assert_eq!(Binding::parse_hint("right/a > right/b").unwrap().steps.len(), 2);
        assert!(Binding::parse_hint("right/b/triple").is_none());

        let mut f = BindingFile::default();
        f.bindings.insert("plugin:p/mine".into(), "right/b > right/b".into());
        f.unbound.push("plugin:p/off".into());
        let actions = [
            ("plugin:q/clash", "right/b/double"), // same shape as the user's: refused
            ("plugin:p/mine", "left/y"),          // the user's binding wins
            ("plugin:p/off", "right/a"),          // left unbound on purpose
            ("plugin:q/old", "left/x/double"),    // the old app's show/hide: refused
            ("plugin:q/grab", "right/grip"),      // the old app's grab: refused
            ("plugin:q/ok", "right/a/long"),
            ("plugin:q/none", ""),
        ];
        let (got, refused) = f.resolve(actions);
        let got: Vec<_> = got.iter().map(|(t, b)| format!("{t} = {b}")).collect();
        assert_eq!(got, ["plugin:p/mine = right/b > right/b", "plugin:q/ok = right/a~0.6"]);
        assert_eq!(refused, ["plugin:q/clash", "plugin:q/old", "plugin:q/grab"]);

        let dir = std::env::temp_dir().join(format!("ld-bindings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plugin-bindings.toml");
        f.save(&path, false).unwrap();
        assert_eq!(BindingFile::load(&path), f);
        assert_eq!(BindingFile::load(&dir.join("missing.toml")), BindingFile::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod recorder_tests {
    use super::*;

    fn c(s: &str) -> Control {
        Control::parse(s).unwrap()
    }

    #[test]
    fn records_taps_holds_and_held_controls() {
        // The trigger that pressed "record" is still down: ignored until let go.
        let mut r = Recorder::new(&[c("right/trigger")], 0.0);
        r.input(c("right/trigger"), false, 0.1);
        for (ctl, down, t) in [
            ("right/b:touch", true, 0.2),
            ("right/b", true, 0.3),
            ("right/b", false, 0.35),
            ("right/b", true, 0.7),
            ("right/b", false, 0.75),
            ("left/grip", true, 1.0),
            ("right/a", true, 1.2),
            ("right/a", false, 2.0),
            ("left/grip", false, 2.1),
        ] {
            r.input(c(ctl), down, t);
        }
        assert!(r.finished(3.0).is_none(), "not 1.5 s yet");
        let b = r.finished(3.6).unwrap();
        assert_eq!(b.to_string(), "right/b > @0.6 right/b > @0.8 left/grip+right/a~0.8");
        // What was recorded is a binding the matcher accepts.
        assert_eq!(Binding::parse(&b.to_string()), Some(b));
    }

    #[test]
    fn nominal_tenths_survive_float_subtraction() {
        // 1.0 -> 1.4 is a nominal 0.4 s hold; in f64 it subtracts to just
        // under 0.4 and must still record as a hold, not a tap.
        let mut r = Recorder::new(&[], 0.0);
        r.input(c("right/a"), true, 1.0);
        r.input(c("right/a"), false, 1.4);
        // The gap from the last done (1.4) to 2.0 is a nominal 0.6 s, so
        // within is @0.9; f64 subtraction makes it a hair over and the
        // ceil would give @1.0.
        r.input(c("right/b"), true, 2.0);
        r.input(c("right/b"), false, 2.1);
        let b = r.binding().unwrap();
        assert_eq!(b.to_string(), "right/a~0.4 > @0.9 right/b");
        // finished exactly 1.5 s after the last event (2.77 -> 4.27
        // subtracts to just under 1.5).
        let mut r = Recorder::new(&[], 0.0);
        r.input(c("right/a"), true, 2.7);
        r.input(c("right/a"), false, 2.77);
        assert!(r.finished(4.27).is_some());
    }

    #[test]
    fn a_repeated_down_does_not_restart_the_step() {
        let mut r = Recorder::new(&[], 0.0);
        r.input(c("right/a"), true, 1.0);
        r.input(c("right/a"), true, 1.3);
        r.input(c("right/a"), false, 1.45);
        assert_eq!(r.binding().unwrap().to_string(), "right/a~0.4");
    }

    #[test]
    fn minus_zero_is_normalised() {
        assert_eq!(Binding::parse("right/a > @-0 right/b").unwrap().to_string(), "right/a > @0 right/b");
        assert_eq!(Binding::parse("right/a~-0").unwrap().to_string(), "right/a");
    }

    #[test]
    fn clear_forgets_held_controls() {
        let mut m = Matcher::new();
        m.add(Binding::parse("left/grip+right/a").unwrap(), "chord");
        assert!(m.input(c("left/grip"), true, 0.0).is_empty());
        m.clear();
        m.add(Binding::parse("left/grip+right/a").unwrap(), "chord");
        // The grip held before clear() must not count as still held.
        assert!(m.input(c("right/a"), true, 0.1).is_empty());
    }
}
