//! Where the wrist menu sits at first, for each kind of controller.
//!
//! An overlay on a controller is placed from the controller's own origin, and that lies
//! elsewhere in the hand for each kind. SteamVR's controller models say where the hand
//! holds them ("handgrip"), so a place found on one kind is carried over to the others.

use std::time::{Duration, Instant};

use glam::{EulerRot, Quat, Vec3};

use crate::config::WristMenuAnchor;
use crate::math::{angle_between, pose_inverse, Pose};

/// Controllers whose hand grip lies in the same place in SteamVR's models.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ControllerKind {
    /// Pico 4 (and Ultra), Touch, Vive wands; also kinds nothing is known about.
    #[default]
    Common,
    Index,
    ViveFocus3,
    SteamFrame,
}

impl ControllerKind {
    /// From SteamVR's controller type.
    pub fn from_type(name: &str) -> Self {
        match name {
            "knuckles" => Self::Index,
            "vive_focus3_controller" => Self::ViveFocus3,
            "frame_controller" => Self::SteamFrame,
            _ => Self::Common,
        }
    }

    /// "handgrip" of the left controller's model: metres, and degrees around X.
    fn grip(self) -> Pose {
        let (at, tilt): ([f32; 3], f32) = match self {
            Self::Common => ([0.0, 0.003, 0.097], 5.037),
            Self::Index => ([0.0, -0.027, 0.140], 9.7),
            Self::ViveFocus3 => ([0.0, 0.003, 0.097], 20.037),
            Self::SteamFrame => ([-0.003117, -0.004277, 0.099501], 2.8091),
        };
        Pose::new(Vec3::from_array(at), Quat::from_rotation_x(tilt.to_radians()))
    }
}

/// Worn on the left arm like a watch. Placed by the user by hand in VR on a Pico 4 (2026-12-25).
/// It is to look right on the arm, not to face the eye squarely: turned to how the wrist was held
/// to look at it, it stood at an angle no watch has. `WristLook` is what allows for the rest.
pub const FITTED: ([f32; 3], [f32; 3]) = ([-0.083, 0.0094, 0.1205], [-2.5, -101.5, -144.1]);

/// `offset_m` and `rotation_deg` (tilt, turn, roll) of a wrist menu nobody moved yet.
pub fn default_place(kind: ControllerKind, anchor: WristMenuAnchor) -> ([f32; 3], [f32; 3]) {
    let (at, deg) = match kind {
        ControllerKind::Common => FITTED,
        _ => {
            let from = ControllerKind::Common.grip();
            let back = from.rotation.inverse();
            let on_grip = Pose::new(back * -from.position, back).composed(&pose(FITTED));
            place(&kind.grip().composed(&on_grip))
        }
    };
    if anchor == WristMenuAnchor::RightHand {
        // The other hand is its mirror image.
        return ([-at[0], at[1], at[2]], [deg[0], -deg[1], -deg[2]]);
    }
    (at, deg)
}

/// The pose of an offset and a rotation as the settings hold them.
pub fn pose((at, deg): ([f32; 3], [f32; 3])) -> Pose {
    let [tilt, turn, roll] = deg.map(f32::to_radians);
    Pose::new(Vec3::from_array(at), Quat::from_euler(EulerRot::YXZ, turn, tilt, roll))
}

/// The other way around.
pub fn place(pose: &Pose) -> ([f32; 3], [f32; 3]) {
    let (turn, tilt, roll) = pose.rotation.to_euler(EulerRot::YXZ);
    (pose.position.to_array(), [tilt, turn, roll].map(f32::to_degrees))
}

/// How long a wrist off the gaze has to be held still before its menu shows.
const HOLD: Duration = Duration::from_millis(120);
/// Held still: no further than this from where the hold began, as the head sees it.
const HOLD_M: f32 = 0.03;
const HOLD_DEG: f32 = 10.0;

/// Decides when the wrist menu shows by itself.
#[derive(Clone, Copy, Debug, Default)]
pub struct WristLook {
    pub shown: bool,
    /// Where the menu was held (from the head), and since when.
    held: Option<(Pose, Instant)>,
}

impl WristLook {
    /// Shows at once when looked at with its face to the eye; elsewhere in view, once it is
    /// turned roughly to the eye or square to the head and held still. The limits are wider
    /// while it shows, so it does not flicker.
    pub fn update(&mut self, now: Instant, head: &Pose, menu: &Pose) {
        let seen = pose_inverse(head).composed(menu);
        let still = match self.held {
            Some((from, since))
                if from.position.distance(seen.position) < HOLD_M
                    && from.rotation.angle_between(seen.rotation).to_degrees() < HOLD_DEG =>
            {
                now.saturating_duration_since(since) >= HOLD
            }
            _ => {
                self.held = Some((seen, now));
                false
            }
        };
        let face = seen.rotation * Vec3::Z;
        let gaze = angle_between(Vec3::NEG_Z, seen.position);
        let facing = face.dot(-seen.position.normalize_or_zero());
        let turned = angle_between(face, -seen.position).min(angle_between(face, Vec3::Z));
        self.shown = if self.shown {
            (gaze <= 40.0 && facing >= 0.1) || (gaze <= 65.0 && turned <= 62.0 && facing > 0.0)
        } else {
            (gaze < 28.0 && facing > 0.35) || (still && gaze < 55.0 && turned < 50.0 && facing > 0.1)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ControllerKind as K;
    use WristMenuAnchor as A;

    #[test]
    fn the_place_in_the_hand_is_the_same_for_every_controller() {
        let in_hand = |kind: K| {
            let grip = kind.grip();
            let p = pose(default_place(kind, A::LeftHand));
            let back = grip.rotation.inverse();
            (back * (p.position - grip.position), back * p.rotation)
        };
        let (at, turned) = in_hand(K::Common);
        for kind in [K::Index, K::ViveFocus3, K::SteamFrame] {
            assert_ne!(default_place(kind, A::LeftHand), default_place(K::Common, A::LeftHand));
            let (p, r) = in_hand(kind);
            assert!(p.distance(at) < 1e-4 && r.dot(turned).abs() > 0.9999, "{kind:?}");
        }
        // The hand holds an Index controller further back.
        assert!(default_place(K::Index, A::LeftHand).0[2] > FITTED.0[2] + 0.03);
    }

    #[test]
    fn the_right_hand_is_a_mirror_image() {
        for kind in [K::Common, K::Index, K::ViveFocus3, K::SteamFrame] {
            let (l, r) = (pose(default_place(kind, A::LeftHand)), pose(default_place(kind, A::RightHand)));
            let mirror = |v: Vec3| Vec3::new(-v.x, v.y, v.z);
            assert!(mirror(l.position).distance(r.position) < 1e-5);
            assert!(mirror(l.rotation * Vec3::Z).distance(r.rotation * Vec3::Z) < 1e-4);
            assert!(mirror(l.rotation * Vec3::Y).distance(r.rotation * Vec3::Y) < 1e-4);
        }
    }

    /// A menu 0.4 m away, `aside` degrees off the gaze, turned `turn` degrees from square to the head.
    fn at(aside: f32, turn: f32) -> (Pose, Pose) {
        // The head looks down and to the side: only what is relative to it counts.
        let head = Pose::new(Vec3::new(0.2, 1.6, 0.1), Quat::from_euler(EulerRot::YXZ, 0.7, -0.4, 0.1));
        let p = Quat::from_rotation_y(-aside.to_radians()) * Vec3::new(0.0, 0.0, -0.4);
        let menu = head.composed(&Pose::new(p, Quat::from_rotation_y(turn.to_radians())));
        (head, menu)
    }

    /// Whether it shows at first, and after it was held there.
    fn seen(shown: bool, aside: f32, turn: f32) -> (bool, bool) {
        let (head, menu) = at(aside, turn);
        let (t, mut look) = (Instant::now(), WristLook { shown, held: None });
        look.update(t, &head, &menu);
        let first = look.shown;
        look.update(t + HOLD, &head, &menu);
        (first, look.shown)
    }

    #[test]
    fn shows_at_once_when_looked_at_and_after_a_hold_elsewhere() {
        assert_eq!(seen(false, 0.0, 0.0), (true, true));
        assert_eq!(seen(false, 20.0, -60.0), (true, true), "looked at, turned to the eye");
        assert_eq!(seen(false, 50.0, 0.0), (false, true), "square to the head, off the gaze");
        assert_eq!(seen(false, 50.0, -95.0), (false, true), "roughly to the eye");
        assert_eq!(seen(false, 50.0, 60.0), (false, false), "turned away");
        assert_eq!(seen(false, 70.0, 0.0), (false, false), "out of view");
        assert_eq!(seen(true, 0.0, 180.0), (false, false), "its back");
        // Between the limits the previous answer stays.
        assert_eq!((seen(true, 60.0, 0.0), seen(false, 60.0, 0.0)), ((true, true), (false, false)));
    }

    #[test]
    fn a_moving_wrist_off_the_gaze_does_not_show() {
        let (t, mut look) = (Instant::now(), WristLook::default());
        for i in 0..20u32 {
            // Swings 15 degrees each 100 ms.
            let (head, menu) = at(50.0, if i % 2 == 0 { 0.0 } else { -15.0 });
            look.update(t + Duration::from_millis(100) * i, &head, &menu);
            assert!(!look.shown);
        }
    }
}
