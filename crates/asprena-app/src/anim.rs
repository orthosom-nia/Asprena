//! Open / close animation of overlays: things grow out of the wrist menu and
//! shrink back into it, or fade in place.
//!
//! Works on the final list of overlays each tick: an overlay that appears
//! starts at 0 and grows to 1; one that leaves the list is kept as a "ghost"
//! (its last spec, not interactive, not re-rendered) until it reaches 0.

use std::collections::HashMap;

use glam::Vec3;
use asprena_core::config::PanelAnimation;
use asprena_core::math::Pose;

use crate::deck::{Placement, SurfaceSpec};

/// Seconds for a full open or close at animation speed 1.
const BASE_SECS: f32 = 0.28;
/// Size at the start of "from the wrist menu" (fraction of full width).
const WRIST_START: f32 = 0.08;
/// Size at the start of "fade".
const FADE_START: f32 = 0.9;

pub struct Anim {
    /// 0 = gone, 1 = fully open.
    pub shown: f32,
    pub open: bool,
    /// Last spec while it was in the list (drawn while closing).
    pub last: SurfaceSpec,
}

#[derive(Default)]
pub struct Animator {
    pub anims: HashMap<String, Anim>,
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

impl Animator {
    /// Advances every animation by `dt` and returns what to draw this tick:
    /// each spec with its eased amount (1 = as specified). `animate` false
    /// shows and hides at once.
    pub fn step(&mut self, specs: &[SurfaceSpec], dt: f32, secs: f32, animate: bool) -> Vec<(SurfaceSpec, f32)> {
        for a in self.anims.values_mut() {
            a.open = false;
        }
        for s in specs {
            match self.anims.get_mut(&s.key) {
                Some(a) => {
                    a.open = true;
                    a.last = s.clone();
                }
                None => {
                    self.anims.insert(
                        s.key.clone(),
                        Anim {
                            shown: if animate { 0.0 } else { 1.0 },
                            open: true,
                            last: s.clone(),
                        },
                    );
                }
            }
        }
        // A clock that went backwards (dt < 0) moves nothing: shown would otherwise
        // leave [0, 1] and take that long again to come back. NaN dt is left as it
        // was: the min/max below ignore it, so it snaps open or shut and recovers.
        let rate = if animate && secs > 0.0 {
            if dt < 0.0 { 0.0 } else { dt / secs }
        } else {
            f32::INFINITY
        };
        self.anims.retain(|_, a| {
            a.shown = if a.open {
                (a.shown + rate).min(1.0)
            } else {
                (a.shown - rate).max(0.0)
            };
            a.open || a.shown > 0.0
        });
        // Specs keep their order; ghosts are drawn after them, in their
        // spec sort order (key breaks ties) so overlapping closing
        // overlays stack the same way every run, not in HashMap order.
        let mut out: Vec<(SurfaceSpec, f32)> = specs
            .iter()
            .map(|s| (s.clone(), ease(self.anims[&s.key].shown)))
            .collect();
        let mut ghosts: Vec<(&String, &Anim)> =
            self.anims.iter().filter(|(_, a)| !a.open).collect();
        ghosts.sort_by(|(ka, a), (kb, b)| a.last.sort.cmp(&b.last.sort).then_with(|| ka.cmp(kb)));
        out.extend(ghosts.into_iter().map(|(_, a)| (a.last.clone(), ease(a.shown))));
        out
    }
}

/// Duration of one open/close for the configured speed.
pub fn duration(speed: f32) -> f32 {
    BASE_SECS / speed.clamp(0.25, 4.0)
}

/// The spec as drawn at eased amount `e`. `origin` is the wrist menu's
/// position in the world (None: fall back to fading in place).
pub fn apply(spec: &SurfaceSpec, e: f32, mode: PanelAnimation, origin: Option<Vec3>) -> SurfaceSpec {
    let mut s = spec.clone();
    // e is an eased amount in [0, 1]; outside that it would extrapolate
    // width/alpha negative, and NaN would poison the spec.
    let e = if e.is_nan() { 0.0 } else { e.clamp(0.0, 1.0) };
    if e >= 1.0 {
        return s;
    }
    let from_wrist = mode == PanelAnimation::FromWrist && origin.is_some();
    let start = if from_wrist { WRIST_START } else { FADE_START };
    s.width_m *= start + (1.0 - start) * e;
    s.alpha *= e;
    if from_wrist {
        if let (Placement::Absolute(p), Some(o)) = (s.placement, origin) {
            s.placement = Placement::Absolute(Pose::new(o.lerp(p.position, e), p.rotation));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::SurfaceId;
    use glam::Quat;
    use asprena_core::math::PanelPlane;

    fn spec(key: &str, at: Vec3) -> SurfaceSpec {
        let pose = Pose::new(at, Quat::IDENTITY);
        SurfaceSpec {
            id: SurfaceId::Keyboard,
            key: key.into(),
            size: (100, 100),
            placement: Placement::Absolute(pose),
            plane: PanelPlane::new(pose, 1.0, 1.0),
            width_m: 1.0,
            curvature: 0.0,
            alpha: 1.0,
            sort: 0,
            interactive: true,
        }
    }

    #[test]
    fn opens_then_closes_as_ghost() {
        let mut a = Animator::default();
        let s = spec("kb", Vec3::ZERO);
        let out = a.step(std::slice::from_ref(&s), 0.0, 0.2, true);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].1, 0.0, "starts closed");
        let out = a.step(std::slice::from_ref(&s), 0.1, 0.2, true);
        assert!(out[0].1 > 0.5 && out[0].1 < 1.0);
        let out = a.step(std::slice::from_ref(&s), 0.2, 0.2, true);
        assert_eq!(out[0].1, 1.0);
        // Removed: drawn as a ghost until it reaches 0, then dropped.
        let out = a.step(&[], 0.1, 0.2, true);
        assert_eq!(out.len(), 1);
        assert!(out[0].1 > 0.0 && out[0].1 < 1.0);
        let out = a.step(&[], 0.2, 0.2, true);
        assert!(out.is_empty());
        assert!(a.anims.is_empty());
    }

    #[test]
    fn a_backwards_clock_moves_nothing_and_nan_recovers() {
        let mut a = Animator::default();
        let s = spec("kb", Vec3::ZERO);
        a.step(std::slice::from_ref(&s), 0.0, 0.2, true);
        let half = a.step(std::slice::from_ref(&s), 0.1, 0.2, true)[0].1;
        assert!(half > 0.5 && half < 1.0);
        // Negative dt: neither opening nor closing (as a ghost) moves.
        assert_eq!(a.step(std::slice::from_ref(&s), -1.0, 0.2, true)[0].1, half);
        assert_eq!(a.step(&[], -1.0, 0.2, true)[0].1, half);
        assert!((0.0..=1.0).contains(&a.anims["kb"].shown));
        // NaN dt still snaps shut, as before, instead of sticking at NaN.
        assert!(a.step(&[], f32::NAN, 0.2, true).is_empty());
        assert!(a.anims.is_empty());
        // And NaN dt while opening snaps open.
        a.step(std::slice::from_ref(&s), 0.0, 0.2, true);
        assert_eq!(a.step(std::slice::from_ref(&s), f32::NAN, 0.2, true)[0].1, 1.0);
    }

    #[test]
    fn no_animation_is_instant() {
        let mut a = Animator::default();
        let s = spec("kb", Vec3::ZERO);
        let out = a.step(std::slice::from_ref(&s), 0.0, 0.2, false);
        assert_eq!(out[0].1, 1.0);
        assert!(a.step(&[], 0.0, 0.2, false).is_empty());
    }

    #[test]
    fn from_wrist_starts_small_at_the_wrist() {
        let s = spec("p", Vec3::new(0.0, 1.5, -1.0));
        let wrist = Vec3::new(-0.2, 1.0, -0.3);
        let start = apply(&s, 0.0, PanelAnimation::FromWrist, Some(wrist));
        let Placement::Absolute(p) = start.placement else { panic!() };
        assert!(p.position.distance(wrist) < 1e-5);
        assert!((start.width_m - WRIST_START).abs() < 1e-5);
        assert_eq!(start.alpha, 0.0);
        // Without a wrist menu it fades in place.
        let start = apply(&s, 0.0, PanelAnimation::FromWrist, None);
        let Placement::Absolute(p) = start.placement else { panic!() };
        assert!(p.position.distance(Vec3::new(0.0, 1.5, -1.0)) < 1e-5);
        assert!((start.width_m - FADE_START).abs() < 1e-5);
        // Fully open is untouched.
        let end = apply(&s, 1.0, PanelAnimation::FromWrist, Some(wrist));
        assert_eq!(end.width_m, 1.0);
        assert_eq!(end.alpha, 1.0);
        // Out-of-range e clamps instead of extrapolating negative.
        let neg = apply(&s, -0.5, PanelAnimation::Fade, None);
        assert!(neg.width_m > 0.0 && neg.alpha == 0.0);
        let nan = apply(&s, f32::NAN, PanelAnimation::Fade, None);
        assert!(nan.width_m.is_finite() && nan.alpha == 0.0);
    }

    #[test]
    fn ghosts_keep_sort_order() {
        let mut a = Animator::default();
        let mut hi = spec("hi", Vec3::ZERO);
        hi.sort = 300;
        let mut lo = spec("lo", Vec3::ZERO);
        lo.sort = 200;
        let mut mid = spec("mid", Vec3::ZERO);
        mid.sort = 200;
        a.step(&[hi, lo, mid], 1.0, 0.2, true);
        let out = a.step(&[], 0.05, 0.2, true);
        let keys: Vec<&str> = out.iter().map(|(s, _)| s.key.as_str()).collect();
        assert_eq!(keys, ["lo", "mid", "hi"], "sort, then key");
    }
}
