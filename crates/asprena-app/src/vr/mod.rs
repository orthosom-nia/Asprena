#[cfg(windows)]
pub mod bindings;
mod mock;
#[cfg(windows)]
mod openvr;

pub use mock::MockVr;
#[cfg(windows)]
pub use openvr::OpenVr;

use asprena_core::config::Hand;
use asprena_core::math::Pose;
use asprena_core::wrist_place::ControllerKind;

/// Per-hand controller input.
#[derive(Clone, Copy, Debug, Default)]
pub struct HandInput {
    /// Pointer pose (aim) in standing space.
    pub pose: Option<Pose>,
    /// Trigger click.
    pub click: bool,
    /// Whether the trigger is down is not known (then `click` is false).
    pub trigger_lost: bool,
    /// Grip (grab window).
    pub grab: bool,
    /// Thumbstick position.
    pub stick: [f32; 2],
    /// Touching this hand's A/X: this hand's click becomes a right click.
    pub right_click: bool,
    /// Touching this hand's B/Y: this hand's click becomes a middle click.
    pub middle_click: bool,
    /// Read only for bindings (asprena_core::bindings): A/X, B/Y and the stick
    /// pressed in, the trigger and the stick touched.
    pub primary: bool,
    pub secondary: bool,
    pub stick_click: bool,
    pub trigger_touch: bool,
    pub stick_touch: bool,
}

/// How far a stick may lean and still count as let go.
const STICK_REST: f32 = 0.3;

/// What of a hand is kept from the VR game. A/X and B/Y never are: pointing uses only
/// their touch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Blocked {
    /// Trigger and grip.
    pub buttons: bool,
    pub stick: bool,
}

/// What Asprena would do with a hand's stick now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StickUse {
    /// Left and right.
    pub x: bool,
    /// Up and down.
    pub y: bool,
    /// Also takes a push that began in the game (the hand holds a window).
    pub at_once: bool,
}

/// Whose a hand's stick is, the game's or Asprena's. SteamVR gives away only the whole
/// stick, so a push belongs to one of them from its start until the stick is let go: to
/// Asprena if that uses the direction it is pushed in, or else to the game.
#[derive(Clone, Copy, Debug, Default)]
pub struct StickOwner {
    asprena: bool,
    pushed: bool,
}

impl StickOwner {
    /// Returns whether the stick is kept from the game.
    pub fn update(&mut self, uses: StickUse, [x, y]: [f32; 2]) -> bool {
        let began = !std::mem::replace(&mut self.pushed, x * x + y * y > STICK_REST * STICK_REST);
        let used = if x.abs() > y.abs() { uses.x } else { uses.y };
        if !self.pushed {
            // Kept before it is pushed, so that the game does not see the start of a scroll.
            self.asprena = uses.x || uses.y;
        } else if uses.at_once {
            self.asprena |= used;
        } else if began {
            self.asprena = used;
        }
        self.asprena
    }

    /// The push going on is the game's: Asprena leaves it alone.
    pub fn is_games(&self) -> bool {
        self.pushed && !self.asprena
    }
}

/// Whether a hand's trigger and grip are kept from the VR game because it points at one of
/// Asprena's surfaces. It starts only while the hand is idle, so a press that began
/// in the game (holding an object) is never cut off halfway; it ends once
/// the hand is off Asprena and idle again, so the game never sees a press begin in
/// the middle (a click dragged off a panel). An unknown trigger (`trigger_lost`)
/// counts as busy for both.
pub fn pointing_block(was: bool, pointing: bool, hand: &HandInput) -> bool {
    let busy = hand.click || hand.grab || hand.trigger_lost;
    if was {
        pointing || busy
    } else {
        pointing && !busy
    }
}

#[derive(Clone, Debug, Default)]
pub struct VrInputState {
    pub left: HandInput,
    pub right: HandInput,
    /// Show/hide windows button (double press handled by the app).
    pub toggle: bool,
    /// Right stick pressed in (with X touched, twice: keyboard).
    pub keyboard_stick: bool,
    /// 0..1 battery levels, None when unknown.
    pub battery_hmd: Option<f32>,
    pub battery_left: Option<f32>,
    pub battery_right: Option<f32>,
}

impl VrInputState {
    /// A button that can open something (or that a plugin's action is bound to) is down. Not
    /// the trigger and the grip: a game uses them all the time.
    pub fn pressing(&self) -> bool {
        self.toggle
            || self.keyboard_stick
            || [&self.left, &self.right].iter().any(|h| h.primary || h.secondary || h.stick_click)
    }

    pub fn hand(&self, hand: Hand) -> &HandInput {
        match hand {
            Hand::Left => &self.left,
            Hand::Right => &self.right,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct VrFrame {
    pub hmd: Pose,
    pub hmd_valid: bool,
    pub input: VrInputState,
    pub dashboard_visible: bool,
    pub should_quit: bool,
    pub left_device_index: Option<u32>,
    pub right_device_index: Option<u32>,
    /// Raw device poses (what device-relative overlays attach to).
    pub left_device_pose: Option<Pose>,
    pub right_device_pose: Option<Pose>,
    /// Left and right; None while there is no controller.
    pub controllers: [Option<ControllerKind>; 2],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HmdActivity {
    #[default]
    Unknown,
    Active,
    Idle,
    Standby,
}

impl HmdActivity {
    /// True when the headset is in standby (not worn). `Idle` does not count: SteamVR only
    /// promises that a headset whose proximity sensor sees a head never goes to *sleep*
    /// (openvr wiki, "Device sleep states"), and nothing about idle.
    /// `Unknown` is treated as active so drivers that do not report activity
    /// are never throttled by mistake.
    pub fn is_standby(self) -> bool {
        self == Self::Standby
    }
}

pub trait VrBackend {
    fn poll(&mut self) -> anyhow::Result<VrFrame>;
    fn hmd_activity(&self) -> HmdActivity {
        HmdActivity::Unknown
    }
    fn haptic(&mut self, hand: Hand, duration: f32, frequency: f32, amplitude: f32);
    fn set_action_manifest(&mut self, path: &std::path::Path) -> anyhow::Result<()>;
    fn register_manifest(&mut self, path: &std::path::Path) -> anyhow::Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hand(click: bool, grab: bool) -> HandInput {
        HandInput { click, grab, ..Default::default() }
    }

    #[test]
    fn starts_only_when_idle() {
        assert!(pointing_block(false, true, &hand(false, false)));
        // Holding something in the game: left alone.
        assert!(!pointing_block(false, true, &hand(true, false)));
        assert!(!pointing_block(false, true, &hand(false, true)));
        assert!(!pointing_block(false, false, &hand(false, false)));
    }

    #[test]
    fn ends_only_off_asprena_and_idle() {
        // Still pointing: stays, whatever is pressed.
        assert!(pointing_block(true, true, &hand(true, false)));
        // Off Asprena but a click still going: stays until let go.
        assert!(pointing_block(true, false, &hand(true, false)));
        // Off and idle: back to the game at once.
        assert!(!pointing_block(true, false, &hand(false, false)));
    }

    #[test]
    fn unknown_trigger_counts_as_busy() {
        let lost = HandInput { trigger_lost: true, ..Default::default() };
        // Not blocked + pointing + unknown trigger: stays unblocked.
        assert!(!pointing_block(false, true, &lost));
        // Blocked + off Asprena + unknown trigger: stays blocked until known idle.
        assert!(pointing_block(true, false, &lost));
        // Once trigger is known idle again: unblocks.
        assert!(!pointing_block(true, false, &hand(false, false)));
    }

    const SCROLL: StickUse = StickUse { x: false, y: true, at_once: false };
    const NONE: StickUse = StickUse { x: false, y: false, at_once: false };
    const HOLD: StickUse = StickUse { x: true, y: true, at_once: true };

    #[test]
    fn a_stick_asprena_does_not_use_is_the_games() {
        let mut s = StickOwner::default();
        for stick in [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [0.0, 0.0]] {
            assert!(!s.update(NONE, stick), "{stick:?}");
        }
    }

    #[test]
    fn a_scroll_is_asprenas_and_a_turn_is_the_games() {
        let mut s = StickOwner::default();
        assert!(s.update(SCROLL, [0.0, 0.0]), "kept before it is pushed");
        assert!(s.update(SCROLL, [0.1, 0.6]) && !s.is_games());
        assert!(s.update(SCROLL, [0.8, 0.5]), "one push, one owner");
        assert!(s.update(NONE, [0.0, 0.9]), "a scroll that leaves the panel, until let go");
        assert!(!s.update(NONE, [0.0, 0.0]));
        s.update(SCROLL, [0.0, 0.0]);
        assert!(!s.update(SCROLL, [0.6, 0.1]) && s.is_games());
        assert!(!s.update(SCROLL, [0.4, 0.7]) && s.is_games(), "does not scroll either");
        assert!(s.update(SCROLL, [0.0, 0.0]) && !s.is_games());
    }

    #[test]
    fn walking_past_a_panel_goes_on_but_a_held_window_takes_the_stick() {
        let mut s = StickOwner::default();
        assert!(!s.update(NONE, [0.0, 0.9]));
        assert!(!s.update(SCROLL, [0.0, 0.9]) && s.is_games());
        assert!(s.update(HOLD, [0.0, 0.9]) && !s.is_games());
    }

    #[test]
    fn pointing_and_push_in_same_frame_decides_by_direction() {
        let mut s = StickOwner::default();
        assert!(!s.update(NONE, [0.0, 0.0]));
        // Pointing starts on the same frame the stick is pushed in a used direction.
        assert!(s.update(SCROLL, [0.0, 0.6]) && !s.is_games());
        assert!(!s.update(NONE, [0.0, 0.0]));
        // Same-frame pointing start with a push in an unused direction stays the game's.
        assert!(!s.update(SCROLL, [0.6, 0.0]) && s.is_games());
        // Pointing pre-push, then pointing ends on the same frame the push begins.
        assert!(s.update(SCROLL, [0.0, 0.0]));
        assert!(!s.update(NONE, [0.0, 0.6]) && s.is_games());
    }

    #[test]
    fn only_standby_counts_as_standby() {
        assert!(!HmdActivity::Unknown.is_standby());
        assert!(!HmdActivity::Active.is_standby());
        assert!(!HmdActivity::Idle.is_standby());
        assert!(HmdActivity::Standby.is_standby());
        assert!(!MockVr::new().hmd_activity().is_standby());
    }
}
