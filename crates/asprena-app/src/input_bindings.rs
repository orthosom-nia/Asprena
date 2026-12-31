//! The user's controller bindings (asprena_core::bindings) applied to SteamVR input:
//! plugin actions and the hidden Konami code.

use std::path::PathBuf;
use std::time::Instant;

use asprena_core::bindings::{Binding, BindingFile, Button, Control, Hand, Matcher, Recorder, StickDirs};

use crate::vr::{HandInput, VrInputState};

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// (plugin id, action id)
    Plugin(String, String),
    Konami,
}

/// The key a plugin action has in plugin-bindings.toml.
pub fn target_key(plugin: &str, action: &str) -> String {
    format!("plugin:{plugin}/{action}")
}

/// Whether two action lists bind the same: plugin, action and default, in any
/// order. A display name changing, or the list coming back in another order, is
/// no reason to rebuild and drop what is held.
fn same_bindings(a: &[(String, String, String, String)], b: &[(String, String, String, String)]) -> bool {
    fn bound(actions: &[(String, String, String, String)]) -> Vec<(&str, &str, &str)> {
        let mut v: Vec<_> = actions.iter().map(|a| (a.0.as_str(), a.1.as_str(), a.3.as_str())).collect();
        v.sort_unstable();
        v
    }
    a.len() == b.len() && bound(a) == bound(b)
}

pub struct InputBindings {
    path: Option<PathBuf>,
    pub file: BindingFile,
    matcher: Matcher<Target>,
    /// The plugin actions the matcher was built for.
    built_for: Option<Vec<(String, String, String, String)>>,
    /// The plugin actions last seen, kept across a table change so that whether a
    /// binding is taken can be judged on the table as it now stands.
    actions: Vec<(String, String, String, String)>,
    /// Bindings that are down now, so a rebuild can let them go first.
    down: Vec<Target>,
    /// In effect now: (target key, binding).
    pub active: Vec<(String, Binding)>,
    /// Plugin actions whose default binding was taken or not understood.
    pub refused: Vec<String>,
    held: Vec<Control>,
    sticks: [StickDirs; 2],
    start: Instant,
    /// Recording a binding for this target key (the settings page).
    pub recording: Option<(String, Recorder)>,
    /// The last binding the user gave that was refused: (target key, why).
    pub error: Option<(String, BindError)>,
}

/// Why a binding was not taken.
#[derive(Clone, Debug, PartialEq)]
pub enum BindError {
    /// The text is not a binding.
    Unreadable,
    /// The old app already does this with the controllers.
    Reserved,
    /// Another action has this binding (its target key).
    Taken(String),
    /// The binding applies now but could not be written to
    /// plugin-bindings.toml, so it will not survive a restart.
    SaveFailed,
}

impl InputBindings {
    /// Reads `<config>/plugin-bindings.toml` (none: an empty table, nothing saved).
    pub fn new(config_dir: Option<PathBuf>) -> Self {
        let path = config_dir.map(|d| d.join("plugin-bindings.toml"));
        let file = path.as_deref().map(BindingFile::load).unwrap_or_default();
        InputBindings {
            path,
            file,
            matcher: Matcher::new(),
            built_for: None,
            actions: Vec::new(),
            down: Vec::new(),
            active: Vec::new(),
            refused: Vec::new(),
            held: Vec::new(),
            sticks: Default::default(),
            start: Instant::now(),
            recording: None,
            error: None,
        }
    }

    /// The table changed (settings page): saved and applied from the next update.
    /// A save failure is shown on `key`'s row instead of only logged: the
    /// binding works until restart and then silently reverts otherwise.
    pub fn set_file(&mut self, file: BindingFile, key: &str) {
        self.file = file;
        self.error = None;
        if let Some(p) = &self.path {
            if let Err(e) = self.file.save(p, crate::elevation::is_elevated()) {
                log::warn!("{}: {e}", p.display());
                self.error = Some((key.to_string(), BindError::SaveFailed));
            }
        }
        self.built_for = None;
    }

    fn rebuild(&mut self, actions: &[(String, String, String, String)]) {
        let keyed: Vec<(String, &str)> = actions.iter().map(|a| (target_key(&a.0, &a.1), a.3.as_str())).collect();
        let (active, refused) = self.file.resolve(keyed.iter().map(|(k, h)| (k.as_str(), *h)));
        for r in &refused {
            log::info!("binding: {r} keeps no binding (its default is taken or not understood)");
        }
        self.matcher.clear();
        for (key, b) in &active {
            if let Some(a) = actions.iter().find(|a| target_key(&a.0, &a.1) == *key) {
                self.matcher.add(b.clone(), Target::Plugin(a.0.clone(), a.1.clone()));
            }
        }
        self.matcher.add(Binding::konami(), Target::Konami);
        self.active = active;
        self.refused = refused;
        self.built_for = Some(actions.to_vec());
        self.actions = actions.to_vec();
    }

    /// Remembers which bindings are down, and hands the events on.
    fn noted(&mut self, events: Vec<(Target, bool)>) -> Vec<(Target, bool)> {
        for (target, down) in &events {
            if *down {
                self.down.push(target.clone());
            } else if let Some(i) = self.down.iter().position(|d| d == target) {
                self.down.remove(i);
            }
        }
        events
    }

    /// One frame of input. `actions` are the plugin actions registered now. Returns the
    /// bindings that went down or up.
    pub fn update(&mut self, input: &VrInputState, actions: &[(String, String, String, String)]) -> Vec<(Target, bool)> {
        let mut out = Vec::new();
        if self.built_for.as_deref().is_none_or(|built| !same_bindings(built, actions)) {
            // A rebuild forgets what is down, so let it go first: a plugin must not
            // be left holding a button that was let go of, nor told down twice.
            out.extend(self.down.drain(..).map(|t| (t, false)));
            self.rebuild(actions);
        }
        let now = self.start.elapsed().as_secs_f64();
        let mut current = Vec::new();
        for (i, (hand, h)) in [(Hand::Left, &input.left), (Hand::Right, &input.right)].into_iter().enumerate() {
            controls(hand, h, &mut self.sticks[i], &mut current);
        }
        if self.recording.is_some() {
            // Recording: presses go to the recorder only. Letting go still reaches
            // the matcher, so a binding held when recording began is released and
            // its button is not left looking held for the next press.
            let gone: Vec<Control> = self.held.iter().filter(|c| !current.contains(c)).copied().collect();
            let pressed: Vec<Control> = current.iter().filter(|c| !self.held.contains(c)).copied().collect();
            for c in gone {
                if let Some((_, rec)) = &mut self.recording {
                    rec.input(c, false, now);
                }
                // Only what was down before may go up: a hold that ends now must
                // not fire while recording.
                let events = self.matcher.input(c, false, now);
                out.extend(events.into_iter().filter(|(t, down)| !down && self.down.contains(t)));
            }
            if let Some((_, rec)) = &mut self.recording {
                for c in pressed {
                    rec.input(c, true, now);
                }
            }
            self.held = current;
            let finished = self.recording.as_mut().and_then(|(key, rec)| rec.finished(now).map(|b| (key.clone(), b)));
            if let Some((key, b)) = finished {
                self.recording = None;
                let _ = self.set_binding(&key, &b.to_string());
            }
            return self.noted(out);
        }
        let gone: Vec<Control> = self.held.iter().filter(|c| !current.contains(c)).copied().collect();
        for c in gone {
            out.extend(self.matcher.input(c, false, now));
        }
        for c in &current {
            if !self.held.contains(c) {
                out.extend(self.matcher.input(*c, true, now));
            }
        }
        out.extend(self.matcher.tick(now));
        self.held = current;
        self.noted(out)
    }
}

impl InputBindings {
    pub fn start_recording(&mut self, key: &str) {
        let now = self.start.elapsed().as_secs_f64();
        self.recording = Some((key.to_string(), Recorder::new(&self.held, now)));
        self.error = None;
    }

    /// Gives `key` the binding `text`, unless it is unreadable, the old app's, or another
    /// action's. Saved at once.
    pub fn set_binding(&mut self, key: &str, text: &str) -> Result<(), BindError> {
        let result = self.check(key, text);
        match &result {
            Ok(b) => {
                let mut f = self.file.clone();
                f.unbound.retain(|u| u != key);
                f.bindings.insert(key.to_string(), b.to_string());
                self.set_file(f, key);
            }
            Err(e) => self.error = Some((key.to_string(), e.clone())),
        }
        result.map(|_| ())
    }

    fn check(&self, key: &str, text: &str) -> Result<Binding, BindError> {
        let b = Binding::parse(text).ok_or(BindError::Unreadable)?;
        if Binding::reserved().iter().any(|r| r.same_shape(&b)) {
            return Err(BindError::Reserved);
        }
        // Judged on the table as it now stands, not on what the last frame built:
        // a binding just given, just unbound or just reset counts at once. Before
        // any actions are known, the user's own bindings are all there is to see.
        let keyed: Vec<(String, &str)> = self.actions.iter().map(|a| (target_key(&a.0, &a.1), a.3.as_str())).collect();
        let active: Vec<(String, Binding)> = if keyed.is_empty() {
            self.file.bindings.iter().filter_map(|(k, t)| Binding::parse(t).map(|b| (k.clone(), b))).collect()
        } else {
            self.file.resolve(keyed.iter().map(|(k, h)| (k.as_str(), *h))).0
        };
        if let Some((other, _)) = active.iter().find(|(k, o)| k != key && o.same_shape(&b)) {
            return Err(BindError::Taken(other.clone()));
        }
        Ok(b)
    }

    /// Leaves `key` without a binding (its default is not added again).
    pub fn unbind(&mut self, key: &str) {
        let mut f = self.file.clone();
        f.bindings.remove(key);
        if !f.unbound.iter().any(|u| u == key) {
            f.unbound.push(key.to_string());
        }
        self.set_file(f, key);
    }

    /// Back to the plugin's default binding.
    pub fn reset(&mut self, key: &str) {
        let mut f = self.file.clone();
        f.bindings.remove(key);
        f.unbound.retain(|u| u != key);
        self.set_file(f, key);
    }

    /// The binding in effect for `key`, as text.
    pub fn binding_of(&self, key: &str) -> Option<&Binding> {
        self.active.iter().find(|(k, _)| k == key).map(|(_, b)| b)
    }
}

/// True when a binding is a single plain press: the game sees the same
/// press. A touch is not a press, so it does not count as shared; a
/// stick direction does, because tilting the stick is movement the
/// game acts on.
pub fn shared_with_game(b: &Binding) -> bool {
    b.steps.len() == 1
        && b.steps[0].with.is_empty()
        && b.steps[0].hold == 0.0
        && !b.steps[0].control.touch
}

/// The controls of one hand that are down now.
fn controls(hand: Hand, h: &HandInput, sticks: &mut StickDirs, out: &mut Vec<Control>) {
    let press = |b| Control::press(hand, b);
    let touch = |b| Control { hand, button: b, touch: true };
    for (on, c) in [
        (h.click, press(Button::Trigger)),
        (h.grab, press(Button::Grip)),
        (h.primary, press(Button::Primary)),
        (h.secondary, press(Button::Secondary)),
        (h.stick_click, press(Button::Stick)),
        (h.trigger_touch, touch(Button::Trigger)),
        (h.right_click, touch(Button::Primary)),
        (h.middle_click, touch(Button::Secondary)),
        (h.stick_touch, touch(Button::Stick)),
    ] {
        if on {
            out.push(c);
        }
    }
    sticks.update(h.stick[0], h.stick[1]);
    if let Some(d) = sticks.direction() {
        out.push(press(d));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actions() -> Vec<(String, String, String, String)> {
        vec![("p".into(), "go".into(), "Go".into(), "right/a".into())]
    }

    #[test]
    fn plugin_default_fires_and_releases() {
        let mut b = InputBindings::new(None);
        let mut input = VrInputState::default();
        assert!(b.update(&input, &actions()).is_empty());
        input.right.primary = true;
        assert_eq!(b.update(&input, &actions()), [(Target::Plugin("p".into(), "go".into()), true)]);
        input.right.primary = false;
        assert_eq!(b.update(&input, &actions()), [(Target::Plugin("p".into(), "go".into()), false)]);
        // Left unbound by the user: nothing.
        let mut f = BindingFile::default();
        f.unbound.push(target_key("p", "go"));
        b.set_file(f, &target_key("p", "go"));
        input.right.primary = true;
        assert!(b.update(&input, &actions()).is_empty());
    }

    fn go(down: bool) -> (Target, bool) {
        (Target::Plugin("p".into(), "go".into()), down)
    }

    #[test]
    fn letting_go_while_recording_still_releases_the_binding() {
        // Down, record another binding, let go while recording: the plugin is told
        // up, and the next press is not swallowed as already held.
        let mut b = InputBindings::new(None);
        let mut input = VrInputState::default();
        b.update(&input, &actions());
        input.right.primary = true;
        assert_eq!(b.update(&input, &actions()), [go(true)]);
        b.start_recording(&target_key("p", "back"));
        input.right.primary = false;
        assert_eq!(b.update(&input, &actions()), [go(false)]);
        b.recording = None;
        input.right.primary = true;
        assert_eq!(b.update(&input, &actions()), [go(true)]);
    }

    #[test]
    fn a_hold_does_not_fire_while_recording() {
        let acts = vec![("p".into(), "go".into(), "Go".into(), "right/a~0.1".into())];
        let mut b = InputBindings::new(None);
        let mut input = VrInputState::default();
        b.update(&input, &acts);
        input.right.primary = true;
        assert!(b.update(&input, &acts).is_empty());
        b.start_recording(&target_key("p", "back"));
        std::thread::sleep(std::time::Duration::from_millis(150));
        input.right.primary = false;
        assert!(b.update(&input, &acts).is_empty());
    }

    #[test]
    fn renaming_or_reordering_actions_does_not_drop_a_held_binding() {
        let mut b = InputBindings::new(None);
        let mut input = VrInputState::default();
        let both = vec![
            ("p".into(), "go".into(), "Go".into(), "right/a".into()),
            ("p".into(), "back".into(), "Back".into(), "".into()),
        ];
        b.update(&input, &both);
        input.right.primary = true;
        assert_eq!(b.update(&input, &both), [go(true)]);
        // The display name is not part of the binding; nor is the order of the list.
        let renamed = vec![
            ("p".into(), "back".into(), "Back!".into(), "".into()),
            ("p".into(), "go".into(), "Go!".into(), "right/a".into()),
        ];
        assert!(b.update(&input, &renamed).is_empty(), "still held, nothing new");
        input.right.primary = false;
        assert_eq!(b.update(&input, &renamed), [go(false)]);
    }

    #[test]
    fn rebuilding_while_held_sends_one_up() {
        // The plugin goes away while its binding is down: one up, and no second
        // down when it comes back under the same still-held button.
        let mut b = InputBindings::new(None);
        let mut input = VrInputState::default();
        b.update(&input, &actions());
        input.right.primary = true;
        assert_eq!(b.update(&input, &actions()), [go(true)]);
        assert_eq!(b.update(&input, &[]), [go(false)]);
        assert!(b.update(&input, &actions()).is_empty(), "held through the rebuild: no new down");
        input.right.primary = false;
        assert!(b.update(&input, &actions()).is_empty(), "and no second up");
        input.right.primary = true;
        assert_eq!(b.update(&input, &actions()), [go(true)]);
    }

    #[test]
    fn stick_directions_count() {
        let mut b = InputBindings::new(None);
        let mut f = BindingFile::default();
        f.bindings.insert(target_key("p", "go"), "left/up > left/up".into());
        b.set_file(f, &target_key("p", "go"));
        let mut input = VrInputState::default();
        let mut fired = Vec::new();
        for y in [0.9, 0.0, 0.9] {
            input.left.stick = [0.0, y];
            fired.extend(b.update(&input, &actions()));
        }
        assert_eq!(fired, [(Target::Plugin("p".into(), "go".into()), true)]);
    }
}

#[cfg(test)]
mod edit_tests {
    use super::*;

    #[test]
    fn set_unbind_reset_and_record() {
        let acts = vec![
            ("p".to_string(), "go".to_string(), "Go".to_string(), "right/a".to_string()),
            ("p".to_string(), "back".to_string(), "Back".to_string(), "".to_string()),
        ];
        let mut b = InputBindings::new(None);
        let input = VrInputState::default();
        b.update(&input, &acts);
        let go = target_key("p", "go");
        let back = target_key("p", "back");
        assert_eq!(b.binding_of(&go).unwrap().to_string(), "right/a");
        assert!(b.binding_of(&back).is_none());
        assert_eq!(b.set_binding(&back, "left/x > left/x"), Err(BindError::Reserved));
        assert_eq!(b.set_binding(&back, "right/a"), Err(BindError::Taken(go.clone())));
        assert_eq!(b.set_binding(&back, "nonsense"), Err(BindError::Unreadable));
        assert!(b.error.is_some());
        b.set_binding(&back, "right/b~1").unwrap();
        b.unbind(&go);
        b.update(&input, &acts);
        assert!(b.binding_of(&go).is_none());
        assert_eq!(b.binding_of(&back).unwrap().to_string(), "right/b~1");
        b.reset(&go);
        b.update(&input, &acts);
        assert_eq!(b.binding_of(&go).unwrap().to_string(), "right/a");

        // Record: right Y... the left hand's upper button, twice.
        b.start_recording(&back);
        let mut input = VrInputState::default();
        let start = b.start;
        let wait = |secs: f64| while start.elapsed().as_secs_f64() < secs {};
        let base = start.elapsed().as_secs_f64();
        for (on, t) in [(true, 0.0), (false, 0.05), (true, 0.15), (false, 0.2)] {
            wait(base + t);
            input.left.secondary = on;
            assert!(b.update(&input, &acts).is_empty(), "nothing fires while recording");
        }
        assert!(b.recording.is_some());
        wait(base + 1.8);
        b.update(&input, &acts);
        assert!(b.recording.is_none());
        b.update(&input, &acts);
        assert_eq!(b.binding_of(&back).unwrap().to_string(), "left/y > left/y");
        assert!(shared_with_game(b.binding_of(&go).unwrap()));
    }

    #[test]
    fn shared_with_game_counts_presses_and_stick_but_not_touch() {
        let shared = |text: &str| shared_with_game(&Binding::parse(text).unwrap());
        assert!(shared("right/a"));
        assert!(shared("right/up"), "tilting the stick moves in the game too");
        assert!(!shared("right/a:touch"), "a touch is not a press");
        assert!(!shared("right/a > right/a"));
        assert!(!shared("left/grip+right/a"));
    }

    #[test]
    fn taken_is_judged_on_the_table_as_it_now_stands() {
        let acts = vec![
            ("p".to_string(), "go".to_string(), "Go".to_string(), "right/a".to_string()),
            ("p".to_string(), "back".to_string(), "Back".to_string(), "".to_string()),
        ];
        let (go, back) = (target_key("p", "go"), target_key("p", "back"));
        let input = VrInputState::default();

        // Before the first update, two keys given the same shape: the second is taken.
        let mut b = InputBindings::new(None);
        b.set_binding(&back, "right/b").unwrap();
        assert_eq!(b.set_binding(&go, "right/b"), Err(BindError::Taken(back.clone())));

        // Just unbound, its shape is free for another key at once, no frame between.
        let mut b = InputBindings::new(None);
        b.update(&input, &acts);
        b.unbind(&go);
        b.set_binding(&back, "right/a").unwrap();

        // Just reset to its default, its shape is taken again at once.
        let mut b = InputBindings::new(None);
        b.unbind(&go);
        b.update(&input, &acts);
        b.reset(&go);
        assert_eq!(b.set_binding(&back, "right/a"), Err(BindError::Taken(go.clone())));
    }
}
