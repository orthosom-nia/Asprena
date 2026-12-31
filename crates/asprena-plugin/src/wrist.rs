//! The back of the left hand, where the standard wrist menu sits. Other plugins can put
//! their screens beside it and show them under the same rule.

use crate::{Host, Pose, Vec3};
use glam::Quat;

/// Where the user has the wrist menu (set on the host's settings page).
pub fn menu_pose(host: Host) -> Pose {
    host.setting("host.wrist").as_deref().and_then(Pose::parse).unwrap_or_else(default_menu_pose)
}

/// Centre of the wrist menu in the left controller's space: left of the controller (-X),
/// towards the wrist (+Z), turned to face the eyes when the wrist is raised.
/// Same as the current app (fitted in VR, 12-05).
pub fn default_menu_pose() -> Pose {
    Pose::new(
        Vec3::new(-0.025, 0.01, 0.092),
        Quat::from_euler(glam::EulerRot::YXZ, (-115f32).to_radians(), 0.0, (-155f32).to_radians()),
    )
}

/// Width (m) and height (m) of the wrist menu.
pub const MENU_WIDTH_M: f32 = 0.15;
pub const MENU_HEIGHT_M: f32 = 0.11;

/// Whether a screen at `screen` is being looked at, face to the eye. Hysteresis
/// (pass the previous answer as `was`) keeps it from flickering at the edges.
pub fn looking(was: bool, head: &Pose, screen: &Pose) -> bool {
    let to = screen.position - head.position;
    let gaze = angle_deg(head.rotation * Vec3::NEG_Z, to);
    let facing = (screen.rotation * Vec3::Z).dot(-to.normalize_or_zero());
    if gaze < 28.0 && facing > 0.35 {
        true
    } else if gaze > 40.0 || facing < 0.1 {
        false
    } else {
        was
    }
}

fn angle_deg(a: Vec3, b: Vec3) -> f32 {
    if a.length() < 1e-6 || b.length() < 1e-6 {
        return 180.0;
    }
    a.normalize().dot(b.normalize()).clamp(-1.0, 1.0).acos().to_degrees()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_when_looked_at_with_face_to_the_eye() {
        let head = Pose::new(Vec3::new(0.0, 1.6, 0.0), Quat::IDENTITY);
        let ahead = Pose::new(Vec3::new(0.0, 1.6, -0.4), Quat::IDENTITY);
        assert!(looking(false, &head, &ahead));
        let away = Pose::new(ahead.position, Quat::from_rotation_y(std::f32::consts::PI));
        assert!(!looking(true, &head, &away));
        // 35 degrees off the gaze: keeps the previous state (hysteresis).
        let off = Pose::new(Vec3::new(0.4 * 35f32.to_radians().tan(), 1.6, -0.4), Quat::IDENTITY);
        assert!(looking(true, &head, &off));
        assert!(!looking(false, &head, &off));
    }
}
