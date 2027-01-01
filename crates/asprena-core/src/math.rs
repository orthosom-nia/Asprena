//! Small 3D math helpers shared by pointer, panel layout and OpenVR code.

use glam::{Mat3, Quat, Vec2, Vec3};

pub const DEG: f32 = std::f32::consts::PI / 180.0;

/// A pose in SteamVR standing space. +Y up, -Z forward.
///
/// Contract: `rotation` is a finite unit quaternion. That is not checked:
/// a non-unit quaternion scales transformed vectors by |q|^2 (and its
/// inverse by 1/|q|^2), and a NaN quaternion propagates NaN through
/// everything -- there is no identity fallback. Constructors that take
/// outside data (pose_from_array) normalise; direct field writes are the
/// caller's responsibility.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: Vec3,
    pub rotation: Quat,
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        }
    }
}

impl Pose {
    pub fn new(position: Vec3, rotation: Quat) -> Self {
        Self { position, rotation }
    }
    pub fn forward(&self) -> Vec3 {
        self.rotation * -Vec3::Z
    }
    pub fn right(&self) -> Vec3 {
        self.rotation * Vec3::X
    }
    pub fn up(&self) -> Vec3 {
        self.rotation * Vec3::Y
    }
    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        self.position + self.rotation * p
    }
    pub fn inverse_transform_point(&self, p: Vec3) -> Vec3 {
        self.rotation.inverse() * (p - self.position)
    }
    pub fn inverse_transform_dir(&self, d: Vec3) -> Vec3 {
        self.rotation.inverse() * d
    }

    pub fn composed(&self, local: &Pose) -> Pose {
        Pose {
            position: self.position + self.rotation * local.position,
            rotation: (self.rotation * local.rotation).normalize(),
        }
    }

}

/// A flat rectangular panel in world space. Local +Z is the front normal,
/// local +Y is up and local +X is right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelPlane {
    pub pose: Pose,
    pub width_m: f32,
    pub height_m: f32,
    /// SteamVR overlay curvature (0 = flat, 1 = closed cylinder). The surface
    /// bends towards the viewer around a vertical axis.
    pub curvature: f32,
}

impl PanelPlane {
    pub fn new(pose: Pose, width_m: f32, height_m: f32) -> Self {
        Self {
            pose,
            width_m,
            height_m,
            curvature: 0.0,
        }
    }

    pub fn with_curvature(mut self, curvature: f32) -> Self {
        self.curvature = curvature.clamp(0.0, 1.0);
        self
    }

    /// Returns (u, v, distance) where u/v are 0..1 with v=0 at the top.
    pub fn intersect(&self, ray_origin: Vec3, ray_dir: Vec3) -> Option<PanelHit> {
        let local_o = self.pose.inverse_transform_point(ray_origin);
        let local_d = self.pose.inverse_transform_dir(ray_dir);
        if self.curvature > 0.005 {
            return self.intersect_curved(local_o, local_d);
        }
        if local_d.z.abs() < 1e-6 {
            return None;
        }
        let t = -local_o.z / local_d.z;
        if t <= 0.0 {
            return None;
        }
        let p = local_o + local_d * t;
        let u = p.x / self.width_m + 0.5;
        let v = 0.5 - p.y / self.height_m;
        if !(-0.02..=1.02).contains(&u) || !(-0.02..=1.02).contains(&v) {
            return None;
        }
        Some(PanelHit {
            point: self.pose.transform_point(p),
            uv: Vec2::new(u, v),
            distance: t,
            local: p,
        })
    }

    /// How much farther than `other` this is as seen from `eye` (metres, on average), where one
    /// covers the other; None where neither does.
    fn behind(&self, other: &PanelPlane, eye: Vec3) -> Option<f32> {
        const AT: [f32; 5] = [-0.49, -0.25, 0.0, 0.25, 0.49];
        let (mut sum, mut n) = (0.0, 0);
        for on in [self, other] {
            for (x, y) in AT.iter().flat_map(|x| AT.map(|y| (*x, y))) {
                let to = on.pose.transform_point(Vec3::new(x * on.width_m, y * on.height_m, 0.0)) - eye;
                let dir = to.normalize_or_zero();
                if let (Some(a), Some(b)) = (self.intersect(eye, dir), other.intersect(eye, dir)) {
                    sum += a.distance - b.distance;
                    n += 1;
                }
            }
        }
        (n > 0).then(|| sum / n as f32)
    }

    /// Curved overlay: a cylinder segment of radius r = width / (2π·c) whose
    /// axis is vertical and lies r in front of the panel centre (local +Z).
    fn intersect_curved(&self, o: Vec3, d: Vec3) -> Option<PanelHit> {
        let r = self.width_m / (std::f32::consts::TAU * self.curvature);
        let arc = self.width_m / r; // radians
        let (ox, oz) = (o.x, o.z - r);
        let a = d.x * d.x + d.z * d.z;
        if a < 1e-9 {
            return None;
        }
        let b = 2.0 * (ox * d.x + oz * d.z);
        // ox^2 + oz^2 - r^2 with oz = o.z - r, expanded so the r^2 terms
        // cancel on paper instead of in f32 (r is ~62 m at the curvature
        // floor, and the subtraction lost the hit distance's low bits).
        let c = ox * ox + o.z * (o.z - 2.0 * r);
        let disc = b * b - 4.0 * a * c;
        if disc < 0.0 {
            return None;
        }
        let sq = disc.sqrt();
        let mut best: Option<PanelHit> = None;
        for t in [(-b - sq) / (2.0 * a), (-b + sq) / (2.0 * a)] {
            if t <= 0.0 {
                continue;
            }
            let p = o + d * t;
            // Angle around the axis, 0 at the panel centre (z = 0).
            let phi = p.x.atan2(r - p.z);
            let u = phi / arc + 0.5;
            let v = 0.5 - p.y / self.height_m;
            if !(-0.02..=1.02).contains(&u) || !(-0.02..=1.02).contains(&v) {
                continue;
            }
            if best.map(|h| t < h.distance).unwrap_or(true) {
                best = Some(PanelHit {
                    point: self.pose.transform_point(p),
                    uv: Vec2::new(u, v),
                    distance: t,
                    local: p,
                });
            }
        }
        best
    }

}

#[derive(Clone, Copy, Debug)]
pub struct PanelHit {
    pub point: Vec3,
    pub uv: Vec2,
    pub distance: f32,
    pub local: Vec3,
}

/// Convert a 3x4 row-major OpenVR matrix (HmdMatrix34_t is column-major
/// 3x4 in memory) into a pose. The translation is the fourth column.
pub fn pose_from_matrix(m: &[[f32; 4]; 3]) -> Pose {
    // OpenVR stores m[row][col] with rows 0..3 and columns 0..4. The first
    // three columns are the rotation, the last is translation.
    let r = Mat3::from_cols(
        Vec3::new(m[0][0], m[1][0], m[2][0]),
        Vec3::new(m[0][1], m[1][1], m[2][1]),
        Vec3::new(m[0][2], m[1][2], m[2][2]),
    );
    Pose {
        position: Vec3::new(m[0][3], m[1][3], m[2][3]),
        rotation: Quat::from_mat3(&r).normalize(),
    }
}

pub fn matrix_from_pose(p: &Pose) -> [[f32; 4]; 3] {
    let r = Mat3::from_quat(p.rotation);
    let x = r.x_axis;
    let y = r.y_axis;
    let z = r.z_axis;
    [
        [x.x, y.x, z.x, p.position.x],
        [x.y, y.y, z.y, p.position.y],
        [x.z, y.z, z.z, p.position.z],
    ]
}

/// Packs a pose as `[x, y, z, qx, qy, qz, qw]` for the config file.
pub fn pose_to_array(p: &Pose) -> [f32; 7] {
    [
        p.position.x,
        p.position.y,
        p.position.z,
        p.rotation.x,
        p.rotation.y,
        p.rotation.z,
        p.rotation.w,
    ]
}

/// Inverse of [`pose_to_array`]; rejects non-finite values.
pub fn pose_from_array(a: &[f32; 7]) -> Option<Pose> {
    if a.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let q = Quat::from_xyzw(a[3], a[4], a[5], a[6]);
    if q.length_squared() < 1e-6 {
        return None;
    }
    // A huge finite quaternion overflows length_squared to inf and
    // normalize() would divide by inf, giving the zero rotation. Scale
    // by the largest component first (nonzero: the check above passed).
    let m = a[3].abs().max(a[4].abs()).max(a[5].abs()).max(a[6].abs());
    let q = Quat::from_xyzw(a[3] / m, a[4] / m, a[5] / m, a[6] / m);
    Some(Pose::new(Vec3::new(a[0], a[1], a[2]), q.normalize()))
}

/// The same position with only the heading (yaw) of the rotation kept.
/// Used to place things in front of the user without tilting them.
pub fn level_pose(p: &Pose) -> Pose {
    let f = p.forward();
    let flat = Vec3::new(f.x, 0.0, f.z);
    let yaw = if flat.length_squared() < 1e-6 {
        0.0
    } else {
        // forward is -Z at yaw 0.
        (-flat.x).atan2(-flat.z)
    };
    Pose::new(p.position, Quat::from_rotation_y(yaw))
}

/// Which way the head looks, in 90° steps: down (-1), ahead (0) or up (1).
/// Things that follow the view use this instead of the exact pitch, so
/// they stay level unless the head is clearly turned up or down (lying on
/// the back, looking at the floor).
pub fn view_step(p: &Pose, prev: i8, angle_deg: f32) -> i8 {
    // Enter up/down at `angle_deg`, leave 10° below it so it does not flicker.
    let enter = angle_deg.to_radians().sin();
    let leave = (angle_deg - 10.0).to_radians().sin();
    let y = p.forward().y;
    match prev {
        1 if y > leave => 1,
        -1 if y < -leave => -1,
        _ if y > enter => 1,
        _ if y < -enter => -1,
        _ => 0,
    }
}

/// Things for a head turned up or down lie this far (degrees) from level: to the front of straight
/// up or down, as the neck goes no further. More so below, where the body is in the way.
const UP_TILT: f32 = 80.0;
const DOWN_TILT: f32 = 65.0;

/// The head pose as things are placed by it (see `view_step`): level ahead, or almost
/// straight up/down (see `UP_TILT`) with "up" towards the top of the head.
pub fn view_pose(p: &Pose, step: i8) -> Pose {
    let yaw_towards = |d: Vec3| {
        if d.x * d.x + d.z * d.z < 1e-6 {
            None
        } else {
            Some(Quat::from_rotation_y((-d.x).atan2(-d.z)))
        }
    };
    let up = p.rotation * Vec3::Y;
    let rotation = match step {
        // Looking up: the panel's top points the way the top of the head does.
        1 => yaw_towards(-up)
            .map(|y| y * Quat::from_rotation_x(UP_TILT.to_radians())),
        -1 => yaw_towards(up)
            .map(|y| y * Quat::from_rotation_x(-DOWN_TILT.to_radians())),
        _ => None,
    };
    match rotation {
        Some(r) => Pose::new(p.position, r),
        None => level_pose(p),
    }
}

/// Rotation that looks from `from` towards `to` with the panel facing back
/// (the overlay's +Z points at `from`), kept upright.
pub fn facing_rotation(from: Vec3, to: Vec3) -> Quat {
    let dir = to - from; // where the panel is relative to the viewer
    let flat = Vec3::new(dir.x, 0.0, dir.z);
    let yaw = if flat.length_squared() < 1e-6 {
        0.0
    } else {
        (-flat.x).atan2(-flat.z)
    };
    let horiz = flat.length().max(1e-4);
    let pitch = (dir.y / horiz).atan();
    Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch)
}

/// Inverse transform: `p.composed(&pose_inverse(&p))` is the identity.
pub fn pose_inverse(p: &Pose) -> Pose {
    let inv = p.rotation.inverse();
    Pose::new(inv * -p.position, inv)
}

/// Interpolates between two poses (position lerp, rotation slerp).
pub fn pose_lerp(a: &Pose, b: &Pose, t: f32) -> Pose {
    let t = t.clamp(0.0, 1.0);
    Pose::new(
        a.position.lerp(b.position, t),
        a.rotation.slerp(b.rotation, t).normalize(),
    )
}

/// Dot-product fallback for "is the user looking at this point".
pub fn angle_between(a: Vec3, b: Vec3) -> f32 {
    if a.length() < 1e-6 || b.length() < 1e-6 {
        return 180.0;
    }
    // atan2(|a x b|, a . b) stays accurate near 0 and 180 degrees, where
    // acos(dot) amplifies f32 rounding (parallel vectors read ~0.02 deg).
    // Scaling by the largest component first keeps huge finite inputs
    // from overflowing the cross/dot products into NaN.
    let sa = a.x.abs().max(a.y.abs()).max(a.z.abs());
    let sb = b.x.abs().max(b.y.abs()).max(b.z.abs());
    let (a, b) = (a / sa, b / sb);
    a.cross(b).length().atan2(a.dot(b)) / DEG
}

/// Reacts to a panel being pointed at with a stable, low-jitter ray.
#[derive(Clone, Debug)]
pub struct RaySmoother {
    dir: Vec3,
    pub smoothing: f32,
}

impl Default for RaySmoother {
    fn default() -> Self {
        Self {
            dir: -Vec3::Z,
            smoothing: 0.25,
        }
    }
}

impl RaySmoother {
    pub fn new(smoothing: f32) -> Self {
        Self {
            dir: -Vec3::Z,
            smoothing: smoothing.clamp(0.0, 0.95),
        }
    }
    pub fn reset(&mut self, dir: Vec3) {
        self.dir = dir;
    }
    pub fn update(&mut self, dir: Vec3) -> Vec3 {
        let a = if self.smoothing.is_finite() {
            (1.0 - self.smoothing).clamp(0.02, 1.0)
        } else {
            1.0
        };
        let candidate = self.dir * (1.0 - a) + dir * a;
        // Judge the blend before normalising: when the new direction is
        // nearly opposite the old one the blend collapses towards zero
        // and normalising it would point sideways for a frame. Snap to
        // the new direction instead. (Candidate length < 0.1 happens
        // only for a turn of roughly 168 degrees or more at smoothing
        // 0.5; at the default 0.25 it never triggers.)
        self.dir = if candidate.length() < 0.1 {
            let snapped = dir.normalize_or_zero();
            if snapped == Vec3::ZERO { self.dir } else { snapped }
        } else {
            candidate.normalize_or_zero()
        };
        self.dir
    }
}

/// Adaptive low-pass filter for pointer UV / desktop coordinates.
#[derive(Clone, Debug)]
pub struct OneEuroFilter2 {
    pub min_cutoff: f32,
    pub beta: f32,
    pub d_cutoff: f32,
    x: Option<Vec2>,
    dx: Vec2,
}

impl OneEuroFilter2 {
    pub fn new(min_cutoff: f32, beta: f32) -> Self {
        Self {
            min_cutoff: min_cutoff.max(1e-3),
            beta: beta.max(0.0),
            d_cutoff: 1.0,
            x: None,
            dx: Vec2::ZERO,
        }
    }

    pub fn reset(&mut self) {
        self.x = None;
        self.dx = Vec2::ZERO;
    }

    pub fn filter(&mut self, value: Vec2, dt: f32) -> Vec2 {
        let dt = dt.clamp(1.0 / 240.0, 0.1);
        let Some(prev) = self.x else {
            self.x = Some(value);
            return value;
        };
        let raw_dx = (value - prev) / dt;
        let alpha_d = smoothing_alpha(self.d_cutoff, dt);
        self.dx = self.dx * (1.0 - alpha_d) + raw_dx * alpha_d;
        let cutoff = self.min_cutoff + self.beta * self.dx.length();
        let alpha = smoothing_alpha(cutoff, dt);
        let out = prev * (1.0 - alpha) + value * alpha;
        self.x = Some(out);
        out
    }
}

fn smoothing_alpha(cutoff: f32, dt: f32) -> f32 {
    let tau = 1.0 / (2.0 * std::f32::consts::PI * cutoff.max(1e-4));
    1.0 / (1.0 + tau / dt)
}

/// Double-tap detector.
#[derive(Clone, Debug, Default)]
pub struct DoubleTap {
    last: Option<std::time::Instant>,
    pub window: std::time::Duration,
}

impl DoubleTap {
    pub fn new(window_ms: u64) -> Self {
        Self {
            last: None,
            window: std::time::Duration::from_millis(window_ms),
        }
    }
    pub fn tap(&mut self) -> bool {
        let now = std::time::Instant::now();
        let is_double = self
            .last
            .map(|t| now.duration_since(t) <= self.window)
            .unwrap_or(false);
        self.last = if is_double { None } else { Some(now) };
        is_double
    }
    pub fn reset(&mut self) {
        self.last = None;
    }
}

/// Rejects clicks while the ray is moving quickly, which is the main cause of
/// accidental clicks in VR.
#[derive(Clone, Debug)]
pub struct ClickStabilizer {
    pub movement_threshold: f32,
    pub hold_time: f32,
    still_for: f32,
    last: Option<Vec2>,
}

impl Default for ClickStabilizer {
    fn default() -> Self {
        Self {
            movement_threshold: 12.0,
            hold_time: 0.05,
            still_for: 0.0,
            last: None,
        }
    }
}

impl ClickStabilizer {
    pub fn update(&mut self, pos: Vec2, dt: f32) {
        if let Some(last) = self.last {
            let speed = (pos - last).length() / dt.max(1e-4);
            if speed < self.movement_threshold {
                self.still_for += dt;
            } else {
                self.still_for = 0.0;
            }
        }
        self.last = Some(pos);
    }
    pub fn ready(&self) -> bool {
        self.still_for >= self.hold_time
    }
    pub fn reset(&mut self) {
        self.still_for = 0.0;
        self.last = None;
    }
}

/// The order to draw panels in (0 first, so at the bottom), as seen from `eye`: of two that
/// overlap, the nearer one on top; as far away as each other, the later one. SteamVR goes by
/// the order it is given, and by the distance of the centres only where that is the same: a
/// large panel straight ahead would cover a small one in front of its edge.
pub fn draw_order(panels: &[PanelPlane], eye: Vec3) -> Vec<u32> {
    /// Less than this (metres) is as far away.
    const SAME: f32 = 0.02;
    // For each panel, the ones that must be drawn before it.
    let mut under = vec![0u64; panels.len()];
    for j in 1..panels.len().min(64) {
        for i in 0..j {
            match panels[i].behind(&panels[j], eye) {
                Some(d) if d < -SAME => under[i] |= 1 << j,
                Some(_) => under[j] |= 1 << i,
                None => {}
            }
        }
    }
    let mut order = vec![0; panels.len()];
    let mut left: Vec<usize> = (0..panels.len()).collect();
    for place in 0..panels.len() as u32 {
        let waiting = left.iter().filter(|i| **i < 64).fold(0u64, |m, i| m | 1 << i);
        let far = |i: usize| panels[i].pose.position.distance_squared(eye);
        // Panels that cover each other in a ring: the farthest goes first.
        let next = left.iter().position(|&i| under[i] & waiting == 0)
            .or_else(|| (0..left.len()).max_by(|&a, &b| far(left[a]).total_cmp(&far(left[b]))));
        if let Some(k) = next {
            order[left.remove(k)] = place;
        }
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ray_smoother_snaps_on_a_near_reversal_instead_of_pointing_sideways() {
        let mut r = RaySmoother::new(0.5);
        r.reset(-Vec3::Z);
        // Almost exactly opposite: the blend collapses, so snap.
        let out = r.update(Vec3::new(0.01, 0.0, 1.0).normalize());
        assert!(out.z > 0.99, "{out:?}");
        // A normal turn still blends.
        let mut r = RaySmoother::new(0.5);
        r.reset(-Vec3::Z);
        let out = r.update(Vec3::X);
        assert!(out.x > 0.5 && out.z < -0.5, "{out:?}");
    }

    #[test]
    fn view_steps_in_90_degrees() {
        let pitch = |deg: f32| {
            Pose::new(
                Vec3::ZERO,
                Quat::from_rotation_y(0.7) * Quat::from_rotation_x(deg.to_radians()),
            )
        };
        assert_eq!(view_step(&pitch(40.0), 0, 72.0), 0);
        assert_eq!(view_step(&pitch(75.0), 0, 72.0), 1);
        // Hysteresis: stays up until below 62°.
        assert_eq!(view_step(&pitch(65.0), 1, 72.0), 1);
        assert_eq!(view_step(&pitch(55.0), 1, 72.0), 0);
        assert_eq!(view_step(&pitch(-80.0), 0, 72.0), -1);
        assert_eq!(view_step(&pitch(50.0), 0, 45.0), 1);

        // Ahead: level, same heading.
        let v = view_pose(&pitch(40.0), 0);
        assert!(v.forward().y.abs() < 1e-4);
        assert!(v.forward().dot(level_pose(&pitch(0.0)).forward()) > 0.999);
        // Lying on the back (looking straight up): faces up, top towards
        // the top of the head.
        let head = pitch(88.0);
        let v = view_pose(&head, 1);
        assert!((angle_between(v.forward(), Vec3::Y) - 10.0).abs() < 0.1);
        assert!((v.rotation * Vec3::Y).dot(head.rotation * Vec3::Y) > 0.96);
        // Looking straight down.
        let head = pitch(-85.0);
        let v = view_pose(&head, -1);
        assert!((angle_between(v.forward(), -Vec3::Y) - 25.0).abs() < 0.1);
        assert!((v.rotation * Vec3::Y).dot(head.rotation * Vec3::Y) > 0.9);
        // To the front of straight up or down, wherever the head looks.
        for (deg, step) in [(50.0, 1), (100.0, 1), (-50.0, -1)] {
            let front = pitch(0.0).forward();
            assert!(view_pose(&pitch(deg), step).forward().dot(front) > 0.1, "{deg}");
        }
    }

    #[test]
    fn ray_hits_center() {
        let p = PanelPlane::new(
            Pose::new(Vec3::new(0.0, 0.0, 0.0), Quat::IDENTITY),
            1.0,
            0.5,
        );
        let hit = p
            .intersect(Vec3::new(0.0, 0.0, 2.0), Vec3::new(0.0, 0.0, -1.0))
            .unwrap();
        assert!((hit.uv.x - 0.5).abs() < 1e-5);
        assert!((hit.uv.y - 0.5).abs() < 1e-5);
        assert!((hit.distance - 2.0).abs() < 1e-5);
    }

    #[test]
    fn the_panel_in_front_is_drawn_on_top() {
        let eye = Vec3::new(0.0, 1.6, 0.0);
        let flat = |x: f32, y: f32, z: f32, w: f32| PanelPlane::new(Pose::new(Vec3::new(x, y, z), Quat::IDENTITY), w, w * 0.5625);
        let large = flat(0.0, 1.6, -1.0, 2.0);
        // In front of the large one's edge, though its centre is farther away.
        let small = flat(0.7, 1.3, -0.9, 0.5);
        assert!(small.pose.position.distance(eye) > large.pose.position.distance(eye));
        assert_eq!(draw_order(&[large, small], eye), [0, 1]);
        assert_eq!(draw_order(&[small, large], eye), [1, 0]);
        // Added later, but put behind.
        assert_eq!(draw_order(&[large, flat(0.7, 1.3, -1.2, 0.5)], eye), [1, 0]);
        // As far away as each other: the later one on top.
        assert_eq!(draw_order(&[large, flat(0.1, 1.6, -0.995, 2.0)], eye), [0, 1]);
        assert_eq!(draw_order(&[flat(0.1, 1.6, -0.995, 2.0), large], eye), [0, 1]);
        // Curved, side by side, many, none.
        assert_eq!(draw_order(&[flat(0.7, 1.3, -0.8, 0.5), large.with_curvature(0.1)], eye), [1, 0]);
        assert_eq!(draw_order(&[flat(-2.0, 1.6, -1.0, 0.5), flat(2.0, 1.6, -1.5, 0.5)], eye), [0, 1]);
        let stack: Vec<_> = (0..32).map(|i| flat(0.0, 1.6, -1.0 - i as f32 * 0.05, 0.6)).collect();
        assert_eq!(draw_order(&stack, eye), (0..32).rev().collect::<Vec<u32>>());
        assert!(draw_order(&[], eye).is_empty());
    }

    #[test]
    fn ray_misses_outside() {
        let p = PanelPlane::new(Pose::default(), 1.0, 0.5);
        assert!(p.intersect(Vec3::new(2.0, 0.0, 2.0), -Vec3::Z).is_none());
    }

    #[test]
    fn matrix_round_trip() {
        let q = Quat::from_euler(glam::EulerRot::YXZ, 30.0 * DEG, -10.0 * DEG, 5.0 * DEG);
        let p = Pose::new(Vec3::new(1.0, 2.0, 3.0), q);
        let m = matrix_from_pose(&p);
        let q = pose_from_matrix(&m);
        assert!((q.position - p.position).length() < 1e-5);
        assert!((q.rotation.dot(p.rotation)).abs() > 0.9999);
    }

    #[test]
    fn angle_between_is_exact_at_the_ends_and_for_huge_inputs() {
        assert_eq!(angle_between(Vec3::new(1.0, 2.0, 3.0), Vec3::new(2.0, 4.0, 6.0)), 0.0);
        assert!((angle_between(Vec3::X, -Vec3::X) - 180.0).abs() < 1e-4);
        assert!((angle_between(Vec3::X, Vec3::Y) - 90.0).abs() < 1e-4);
        // Components past ~1e19 overflowed dot/length into NaN.
        assert_eq!(angle_between(Vec3::new(1e30, 0.0, 0.0), Vec3::new(1e30, 0.0, 0.0)), 0.0);
        assert!((angle_between(Vec3::new(1e30, 0.0, 0.0), Vec3::new(0.0, 1e30, 0.0)) - 90.0).abs() < 1e-4);
        assert_eq!(angle_between(Vec3::ZERO, Vec3::X), 180.0);
    }

    #[test]
    fn pose_from_array_normalises_a_huge_quaternion() {
        // |q|^2 overflows f32 here; the rotation must not collapse to zero.
        let p = pose_from_array(&[0.0, 0.0, 0.0, 2e19, 0.0, 0.0, 2e19]).unwrap();
        assert!((p.rotation.length() - 1.0).abs() < 1e-6);
        assert!((p.forward().length() - 1.0).abs() < 1e-6);
        assert!(pose_from_array(&[0.0; 7]).is_none());
    }

    #[test]
    fn curved_hit_near_the_curvature_floor_keeps_its_distance() {
        // r ~ 62 m: forming c as oz^2 - r^2 cancelled ~3900 against ~3900
        // and moved t by ~1e-5. Compare against the same quadratic in f64.
        let plane = PanelPlane::new(Pose::new(Vec3::ZERO, Quat::IDENTITY), 2.0, 1.0)
            .with_curvature(0.0051);
        let eye = Vec3::new(0.0, 0.0, 0.05);
        let dir = (Vec3::new(0.9, 0.0, 0.0065) - eye).normalize();
        let hit = plane.intersect(eye, dir).expect("hit");
        let r = 2.0f64 / (std::f64::consts::TAU * 0.0051);
        let (ox, oz) = (0.0f64, 0.05 - r);
        let (dx, dz) = (dir.x as f64, dir.z as f64);
        let a = dx * dx + dz * dz;
        let half_b = ox * dx + oz * dz;
        let c = ox * ox + 0.05 * (0.05 - 2.0 * r);
        // The eye is inside the cylinder, so the hit is the positive root.
        let t = (-half_b + (half_b * half_b - a * c).sqrt()) / a;
        assert!((hit.distance as f64 - t).abs() < 2e-6, "{} vs {t}", hit.distance);
    }

    #[test]
    fn double_tap_window() {
        let mut d = DoubleTap::new(1000);
        assert!(!d.tap());
        assert!(d.tap());
    }

    #[test]
    fn inverse_roundtrip() {
        let p = Pose::new(
            Vec3::new(1.0, 2.0, -3.0),
            Quat::from_euler(glam::EulerRot::YXZ, 0.7, -0.3, 0.2),
        );
        let id = p.composed(&pose_inverse(&p));
        assert!(id.position.length() < 1e-5);
        assert!(id.rotation.angle_between(Quat::IDENTITY) < 1e-4);
    }

    #[test]
    fn panel_facing_viewer_is_hit_in_the_middle() {
        let eye = Vec3::new(0.3, 1.6, 0.2);
        for target in [
            Vec3::new(0.3, 1.2, -0.8),
            Vec3::new(1.5, 2.0, 0.0),
            Vec3::new(-1.0, 1.0, 1.5),
        ] {
            let plane = PanelPlane::new(Pose::new(target, facing_rotation(eye, target)), 1.0, 0.6);
            let hit = plane.intersect(eye, (target - eye).normalize()).expect("hit");
            assert!((hit.uv.x - 0.5).abs() < 1e-3 && (hit.uv.y - 0.5).abs() < 1e-3);
            // Aiming a little higher lands nearer the top (v smaller).
            let up = plane.intersect(eye, (target + Vec3::Y * 0.1 - eye).normalize()).unwrap();
            assert!(up.uv.y < 0.5);
        }
    }

    #[test]
    fn world_pose_survives_anchor_roundtrip() {
        let anchor = level_pose(&Pose::new(Vec3::new(0.5, 1.7, -0.2), Quat::from_rotation_y(1.1)));
        let world = Pose::new(Vec3::new(1.0, 1.4, -1.0), Quat::from_rotation_y(0.4));
        let local = pose_inverse(&anchor).composed(&world);
        let back = anchor.composed(&local);
        assert!(back.position.distance(world.position) < 1e-5);
        let arr = pose_to_array(&local);
        let again = pose_from_array(&arr).unwrap();
        assert!(again.position.distance(local.position) < 1e-6);
    }

    #[test]
    fn curved_panel_maps_edges_like_steamvr() {
        // Viewer 1 m in front of a 1 m wide panel with curvature 0.2.
        let plane = PanelPlane::new(Pose::new(Vec3::ZERO, Quat::IDENTITY), 1.0, 0.5)
            .with_curvature(0.2);
        let eye = Vec3::new(0.0, 0.0, 1.0);
        let centre = plane.intersect(eye, -Vec3::Z).unwrap();
        assert!((centre.uv.x - 0.5).abs() < 1e-4 && centre.distance > 0.99);
        // The right edge is the point at angle arc/2 on the cylinder.
        let r = 1.0 / (std::f32::consts::TAU * 0.2);
        let half = 1.0 / r / 2.0;
        let edge = Vec3::new(r * half.sin(), 0.0, r - r * half.cos());
        let hit = plane.intersect(eye, (edge - eye).normalize()).unwrap();
        assert!((hit.uv.x - 1.0).abs() < 1e-3, "{:?}", hit.uv);
        // The curved edge is nearer to the viewer than a flat edge would be.
        assert!(edge.z > 0.1);
    }
}
