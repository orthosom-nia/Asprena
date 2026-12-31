use std::time::Instant;

use glam::{Quat, Vec3};
use asprena_core::math::Pose;

use super::{HandInput, HmdActivity, VrBackend, VrFrame, VrInputState};

/// Stand-in VR for the smoke test and CI (`--smoke-test`).
pub struct MockVr {
    start: Instant,
}

impl Default for MockVr {
    fn default() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl MockVr {
    pub fn new() -> Self {
        Self::default()
    }
}

impl VrBackend for MockVr {
    fn poll(&mut self) -> anyhow::Result<VrFrame> {
        let t = self.start.elapsed().as_secs_f32();
        // Slow gentle sway so the preview is alive but not distracting.
        let yaw = (t * 0.12).sin() * 0.08;
        let hmd = Pose::new(Vec3::new(0.0, 1.65, 0.0), Quat::from_rotation_y(yaw));
        let left = Pose::new(Vec3::new(-0.35, 1.15, -0.35), Quat::from_rotation_y(0.4));
        let right = Pose::new(Vec3::new(0.35, 1.15, -0.35), Quat::from_rotation_y(-0.4));
        Ok(VrFrame {
            hmd,
            hmd_valid: true,
            input: VrInputState {
                left: HandInput {
                    pose: Some(left),
                    ..Default::default()
                },
                right: HandInput {
                    pose: Some(right),
                    ..Default::default()
                },
                battery_hmd: Some(0.86),
                battery_left: Some(0.72),
                battery_right: Some(0.75),
                ..Default::default()
            },
            dashboard_visible: false,
            should_quit: false,
            left_device_index: Some(1),
            right_device_index: Some(2),
            left_device_pose: Some(left),
            right_device_pose: Some(right),
            controllers: [Some(Default::default()); 2],
        })
    }

    fn hmd_activity(&self) -> HmdActivity {
        HmdActivity::Active
    }

    fn haptic(&mut self, _hand: asprena_core::config::Hand, _d: f32, _f: f32, _a: f32) {}

    fn set_action_manifest(&mut self, _path: &std::path::Path) -> anyhow::Result<()> {
        Ok(())
    }

    fn register_manifest(&mut self, _path: &std::path::Path) -> anyhow::Result<()> {
        Ok(())
    }
}
