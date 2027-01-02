//! VR interaction: where every overlay sits in the world, two-handed laser
//! pointers, grabbing/moving windows, and on-demand rendering.
//!
//! Layout model (XSOverlay-like "window space"):
//! * a *deck anchor* (position + heading) is set on first start and by
//!   Recenter; panels are stored relative to it, so they stay fixed in the
//!   room and move together on Recenter;
//! * the keyboard and settings are placed in front of the user when opened and
//!   then stay put (grab them to move);
//! * notifications/performance/tutorial cards follow the head lazily;
//! * the wrist menu is attached to the controller.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use glam::{Mat3, Quat, Vec3};
use asprena_core::config::{
    CaptureSource, Hand, InputConfig, PanelAnimation, ToastPosition, WristMenuAnchor, WristMenuStyle,
    KEYBOARD_WIDTH_M, PANEL_WIDTH_M, SETTINGS_WIDTH_M, WRIST_WIDTH_M,
};
use asprena_core::math::{
    facing_rotation, level_pose, pose_from_array, pose_inverse, pose_lerp, pose_to_array,
    view_pose, view_step, PanelHit, PanelPlane, Pose, RaySmoother,
};
use asprena_core::pc_keyboard::PcModifiers;
use asprena_core::wrist_place;
use asprena_gui::{xy, Button, Color, Hand as Pointing, Xy};

use crate::app::App;
use crate::hands::{has_mouse, mouse_hand, other, pointer_of, slack, window_slack, Does, Edge, Touch, Trigger};
use crate::render::{Background, CaptureImage, RenderTexture, SurfaceRenderer};
use crate::state::{SurfaceId, PANEL_BAR_PX};
use crate::ui::surface::Surface;
use crate::ui::wrist_menu::Shape;
use crate::vr::VrBackend;

pub const HANDS: [Hand; 2] = [Hand::Left, Hand::Right];

pub fn hidx(h: Hand) -> usize {
    match h {
        Hand::Left => 0,
        Hand::Right => 1,
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Placement {
    Absolute(Pose),
    Device(u32, Pose),
}

#[derive(Clone, Debug)]
pub struct SurfaceSpec {
    pub id: SurfaceId,
    pub key: String,
    pub size: (u32, u32),
    pub placement: Placement,
    /// World-space plane for ray casting.
    pub plane: PanelPlane,
    pub width_m: f32,
    pub curvature: f32,
    pub alpha: f32,
    pub sort: u32,
    pub interactive: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub id: SurfaceId,
    pub uv: glam::Vec2,
    pub distance: f32,
    pub size: (u32, u32),
    pub width_m: f32,
}

impl Hit {
    /// Where on the surface, in its pixels.
    fn pixel(&self) -> Xy {
        xy(self.uv.x * self.size.0 as f32, self.uv.y * self.size.1 as f32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GrabTarget {
    Panel(usize),
    Keyboard,
    Settings,
    /// Only while "move the wrist menu" is on.
    WristMenu,
    /// A grabbable plugin screen placed in space (dllplugin overlay handle).
    Plugin(u64),
}

#[derive(Clone, Copy, Debug)]
pub struct Grab {
    pub target: GrabTarget,
    /// Target pose in the hand's frame at grab time (pushed/pulled by stick).
    pub offset: Pose,
    /// Started by a double grip: stays held after the grip is let go, until
    /// the next grip press.
    pub latched: bool,
}

#[derive(Default)]
pub struct HandRt {
    pub trigger: Trigger,
    /// What it did in this tick.
    pub edge: Edge,
    /// Its pointer on the surfaces that two hands can use at once.
    pub touch: Touch,
    pub prev_grab: bool,
    /// Trigger as read from SteamVR, before an offhand gesture hid it.
    pub prev_raw_click: bool,
    /// Last grip press (double grip).
    pub last_grip_press: Option<Instant>,
    /// Offhand gesture: trigger pressed (when, on which panel) while the
    /// other hand holds a panel.
    pub offhand_press: Option<(Instant, usize)>,
    /// A single offhand click waiting to see whether a second one follows.
    pub offhand_pending: Option<(Instant, usize)>,
    /// Hide this trigger from the pointer until it is let go.
    pub offhand_mask: bool,
    pub hit: Option<Hit>,
    pub grab: Option<Grab>,
    pub smoother: RaySmoother,
    pub ray: Option<(Vec3, Vec3)>,
}

#[derive(Default)]
pub struct RenderMark {
    pub last: Option<Instant>,
    pub repaint_at: Option<Instant>,
    pub frame: u64,
    /// Which half second of the clock it shows.
    pub half_second: i64,
}

/// How long a surface's picture, or a panel's capture, is kept while not shown (a deck
/// hidden for a moment comes back without making them again).
pub const LET_GO_AFTER: Duration = Duration::from_secs(30);

/// Whether a surface has to be drawn.
#[derive(Clone, Copy, PartialEq)]
enum Due {
    No,
    /// Something was done to it; if that was only pointing, its screen may stay as it is.
    Events,
    Yes,
}

/// The keyboard shown by a plugin (keyboard_show): pinned (it stays while the deck is
/// hidden) until the plugin puts it away.
pub struct KbSession {
    /// Whether the keyboard was open before.
    pub prev_open: bool,
    /// Where it typed before (comes back with it when it was open).
    pub prev_target: crate::state::KeyTarget,
    /// The plugin that showed it.
    pub owner: String,
}

pub struct DeckRt {
    pub hands: [HandRt; 2],
    /// The hand that has the mouse (see `hands`).
    pub active_hand: Hand,
    /// The mouse on the bars of the panels.
    pub bar_touch: Touch,
    pub anchor: Option<Pose>,
    pub anchor_checked: bool,
    /// The anchor was placed while the HMD was not valid yet (from the
    /// fallback pose), so it is re-placed when the HMD appears.
    pub anchor_from_fallback: bool,
    pub kb_world: Option<Pose>,
    pub settings_world: Option<Pose>,
    /// Seconds the splash still shows, counted while the headset is worn. Other things that come by themselves wait for its end.
    pub splash: f32,
    pub follow: HashMap<SurfaceId, Pose>,
    pub marks: HashMap<SurfaceId, RenderMark>,
    /// Re-render every visible surface this frame (state changed).
    pub force_render: bool,
    pub specs: Vec<SurfaceSpec>,
    pub kb_session: Option<KbSession>,
    /// Surface that owns keyboard focus (a text field in settings).
    pub focused: Option<SurfaceId>,
    pub desktop_scroll_acc: f32,
    pub desktop_last: Option<(i32, i32)>,
    /// Screen point of the held button press, and whether it became a drag.
    pub desktop_press: Option<(i32, i32, bool)>,
    /// How far (screen pixels) that press may stray and still be a click.
    pub desktop_slack: f32,
    /// The button held on the desktop, and the keyboard's Shift, Ctrl and Alt held with it.
    pub desktop_button: Option<(u8, PcModifiers)>,
    /// When that button went down.
    pub desktop_pressed_at: Option<Instant>,
    /// The cursor stays where it clicked for a moment, for a double click.
    pub desktop_rest: Option<crate::hands::Rest>,
    /// The held press began on a caption button of Windows' stand-in for a
    /// window that stopped responding: (stand-in, button). It acts when the
    /// button comes up over the same button.
    pub ghost_press: Option<(isize, u32)>,
    /// While a UAC prompt is up: the cursor stays where it was until the
    /// pointer moves on a panel (or presses), so a prompt that appears under
    /// the laser does not move it. `Some(None)`: holding, no point seen yet;
    /// `Some(Some(p))`: holding, first point seen; `None`: not holding.
    pub cursor_hold: Option<Option<(i32, i32)>>,
    pub last_toast_count: usize,
    /// The panels' order (see `draw_order`), and the eye and the planes it is for.
    draw_order: (Vec3, Vec<PanelPlane>, Vec<u32>),
    /// Head direction in 90-degree steps (-1 down, 0 ahead, 1 up); see view_step.
    pub view_step: i8,
    /// Open / close animations of the overlays.
    pub animator: crate::anim::Animator,
    pub last_render: Option<Instant>,
    /// SteamVR overlay keys of plugin screens shown so far (to destroy the ones that went).
    pub plugin_keys: HashSet<String>,
    /// The pointer on a plugin screen: (overlay, last uv, button held down).
    pub plugin_ptr: Option<(u64, glam::Vec2, Option<u32>)>,
    /// The hand driving it.
    pub plugin_hand: Hand,
    /// Plugin screens shown this frame: where (standing space), width (m), height / width.
    pub plugin_screens: HashMap<crate::dllplugin::abi::AspOverlay, (Pose, f32, f32)>,
    /// Surfaces' pictures (renderer targets) not shown, and since when: let go after
    /// [`LET_GO_AFTER`].
    pub unseen: HashMap<String, Instant>,
}

impl Default for DeckRt {
    fn default() -> Self {
        Self {
            hands: Default::default(),
            active_hand: Hand::Right,
            bar_touch: Touch::default(),
            anchor: None,
            anchor_checked: false,
            anchor_from_fallback: false,
            kb_world: None,
            settings_world: None,
            splash: 0.0,
            follow: HashMap::new(),
            marks: HashMap::new(),
            force_render: true,
            specs: Vec::new(),
            kb_session: None,
            focused: None,
            desktop_scroll_acc: 0.0,
            desktop_last: None,
            desktop_press: None,
            desktop_pressed_at: None,
            desktop_rest: None,
            desktop_slack: 0.0,
            desktop_button: None,
            ghost_press: None,
            cursor_hold: None,
            last_toast_count: 0,
            draw_order: Default::default(),
            view_step: 0,
            animator: Default::default(),
            last_render: None,
            plugin_keys: HashSet::new(),
            plugin_ptr: None,
            plugin_hand: Hand::Right,
            plugin_screens: HashMap::new(),
            unseen: HashMap::new(),
        }
    }
}

const KEYBOARD_SIZE: (u32, u32) = (1600, 620);
const SETTINGS_SIZE: (u32, u32) = (1120, 1000);
/// The width that `settings_width_m` is meant for: saved ones keep the size of the text.
const SETTINGS_FULL_WIDTH: f32 = 1600.0;
/// Rendered at 2 px per UI point: the wrist menu is seen
/// from ~30 cm and looked blurry at 1:1. The bar sits at the bottom; the
/// space above it is for the expanded extras.
fn wrist_menu_size(style: WristMenuStyle) -> (u32, u32) {
    let (w, h) = Shape::of(style).size;
    (w as u32 * 2, h as u32 * 2)
}

fn surface_ppp(id: SurfaceId, render_scale: f32) -> f32 {
    match id {
        SurfaceId::WristMenu => 2.0,
        id if supersampled(id) => render_scale,
        _ => 1.0,
    }
}

/// UI-only surfaces drawn above their layout size ("Supersampling"). Panels
/// carry the captured screen and the wrist menu is already drawn at 2x.
fn supersampled(id: SurfaceId) -> bool {
    matches!(
        id,
        SurfaceId::Keyboard | SurfaceId::Settings | SurfaceId::Toast | SurfaceId::Tutorial
    )
}
const TOAST_SIZE: (u32, u32) = (480, 620);

pub const SPLASH_SECS: f32 = 3.0;
const TUTORIAL_SIZE: (u32, u32) = (720, 520);
const LASER_SIZE: (u32, u32) = (1024, 8);
/// How thick a beam is however long it gets (its edges are clear, so it looks thinner).
const LASER_THICK_M: f32 = 0.003;

impl App {
    // ------------------------------------------------------------------
    // Layout
    // ------------------------------------------------------------------

    fn hmd_or_default(&self) -> Pose {
        if self.state.hmd_valid {
            self.state.hmd_pose
        } else {
            Pose::new(Vec3::new(0.0, 1.65, 0.0), Quat::IDENTITY)
        }
    }

    /// Moves the deck anchor (and so every panel) in front of the user and
    /// re-opens the keyboard/settings in front.
    pub fn recenter_deck(&mut self) {
        let anchor = self.summon_base();
        self.deck.anchor = Some(anchor);
        // Placed from the fallback pose: re-place once the HMD is real.
        self.deck.anchor_from_fallback = !self.state.hmd_valid;
        self.state.cfg.deck_anchor = Some(pose_to_array(&anchor));
        self.deck.kb_world = None;
        self.deck.settings_world = None;
        self.deck.follow.clear();
        self.deck.force_render = true;
        self.state.mark_dirty();
    }

    fn ensure_anchor(&mut self) {
        if self.deck.anchor.is_none() {
            self.deck.anchor = self.state.cfg.deck_anchor.as_ref().and_then(pose_from_array);
        }
        if self.state.hmd_valid && (!self.deck.anchor_checked || self.deck.anchor_from_fallback) {
            self.deck.anchor_checked = true;
            // A saved anchor far from where the user stands (play space moved,
            // first start) is useless; place the deck in front instead. An
            // anchor placed from the fallback pose before the HMD appeared
            // is re-placed too, however near it happens to be: it was
            // centred on the origin, not on the user.
            let far = self
                .deck
                .anchor
                .map(|a| a.position.distance(self.state.hmd_pose.position) > 2.5)
                .unwrap_or(true);
            if far || self.deck.anchor_from_fallback {
                self.recenter_deck();
            }
        }
    }

    fn anchor(&self) -> Pose {
        self.deck
            .anchor
            .unwrap_or_else(|| level_pose(&self.hmd_or_default()))
    }

    /// Panel pose relative to the anchor.
    fn panel_local(&self, i: usize) -> Pose {
        let cfg = &self.state.cfg.panels[i];
        if let Some(p) = cfg.local_pose.as_ref().and_then(pose_from_array) {
            return p;
        }
        let yaw = Quat::from_rotation_y(cfg.yaw_deg.to_radians());
        let pitch = Quat::from_rotation_x(cfg.pitch_deg.to_radians());
        Pose::new(
            yaw * Vec3::new(cfg.offset_x_m, cfg.offset_y_m, -cfg.distance_m),
            yaw * pitch,
        )
    }

    pub fn panel_world(&self, i: usize) -> Pose {
        self.anchor().composed(&self.panel_local(i)).composed(&self.bar_gap(i))
    }

    /// Without its bar a panel is lower than with it: this keeps the picture where it was.
    fn bar_gap(&self, i: usize) -> Pose {
        let (cfg, rt) = (&self.state.cfg.panels[i], self.state.panels.get(i));
        let bar = if cfg.show_bar { 0.0 } else { PANEL_BAR_PX * cfg.width_m / rt.map_or(1920, |p| p.surface_size.0).max(1) as f32 };
        Pose::new(Vec3::new(0.0, -bar / 2.0, 0.0), Quat::IDENTITY)
    }

    /// Where things are placed when they appear: in front of the face,
    /// following its full direction (so it also works lying down) when
    /// "summon to view" is on, otherwise level in front.
    fn summon_base(&self) -> Pose {
        let hmd = self.hmd_or_default();
        if self.state.cfg.input.summon_to_view {
            view_pose(&hmd, self.deck.view_step)
        } else {
            level_pose(&hmd)
        }
    }

    fn spawn_in_front(&self, down: f32, distance: f32) -> Pose {
        let hmd = self.hmd_or_default();
        let base = self.summon_base();
        let pos = base.transform_point(Vec3::new(0.0, -down, -distance));
        if self.state.cfg.input.summon_to_view && self.deck.view_step != 0 {
            // Lying down / looking up a step: keep the head's "up".
            Pose::new(pos, base.rotation)
        } else {
            // Face the eye. (With summon-to-view at view_step 0 the base
            // rotation is vertical while the spawn point sits below the
            // eye, which left the surface tilted away from facing.)
            Pose::new(pos, facing_rotation(hmd.position, pos))
        }
    }

    /// Follows the head's heading, and its pitch only in big steps, so it does not bob with
    /// every nod.
    fn follow_head(&mut self, id: SurfaceId, offset: Vec3, dt: f32) -> Pose {
        let hmd = self.hmd_or_default();
        let base = view_pose(&hmd, self.deck.view_step);
        let pos = base.transform_point(offset);
        let rotation = if self.deck.view_step == 0 {
            facing_rotation(hmd.position, pos)
        } else {
            base.rotation
        };
        let target = Pose::new(pos, rotation);
        let cur = self.deck.follow.get(&id).copied().unwrap_or(target);
        let t = 1.0 - (-dt * 4.0).exp();
        let next = pose_lerp(&cur, &target, t);
        self.deck.follow.insert(id, next);
        next
    }

    /// Wrist menu pose relative to the hand. The configured point is the centre
    /// of the bar; the overlay is shifted up so the extras grow upwards.
    /// Where "from the wrist menu" animations start and end: the wrist menu's
    /// place on the hand, whether or not it is showing right now. None when
    /// the wrist menu is off or the hand is not tracked.
    fn wrist_origin(&self) -> Option<Vec3> {
        let (_, pose) = self.wrist_device()?;
        Some(pose.composed(&self.wrist_menu_local()).position)
    }

    /// The controller the wrist menu sits on (device index and pose). None
    /// when the wrist menu is off or the hand is not tracked.
    fn wrist_device(&self) -> Option<(u32, Pose)> {
        let w = &self.state.cfg.wrist_menu;
        if !w.enabled {
            return None;
        }
        match w.anchor {
            WristMenuAnchor::LeftHand => Some((self.state.left_device?, self.state.left_device_pose?)),
            WristMenuAnchor::RightHand => Some((self.state.right_device?, self.state.right_device_pose?)),
        }
    }

    /// What DLL plugins may read of VR this frame: poses, batteries, and the reserved
    /// settings `host.view` (where new things open), `host.wrist` (the wrist menu relative
    /// to its hand) and `host.hidden` (the deck is hidden).
    pub(crate) fn feed_plugins_vr(&self) {
        if self.dll_plugins.loaded.is_empty() {
            return;
        }
        let vr = self.vr.is_some();
        let head = (vr && self.state.hmd_valid).then_some(self.state.hmd_pose);
        let left = self.state.left_device_pose.filter(|_| vr);
        let right = self.state.right_device_pose.filter(|_| vr);
        let b = &self.state.battery;
        self.dll_plugins.set_vr([head, left, right], [b.left.filter(|_| vr), b.right.filter(|_| vr)]);
        let view = head.map(|_| self.summon_base());
        self.dll_plugins.set_host_pose("host.view", view.as_ref());
        let wrist = self.wrist_menu_local();
        self.dll_plugins.set_host_pose("host.wrist", Some(&wrist));
        self.dll_plugins.set_host_str("host.hidden", Some(if !self.state.deck_visible { "true" } else { "false" }));
        let t = &self.state.theme;
        self.dll_plugins.set_host_str("host.theme", Some(if t.dark { "dark" } else { "light" }));
        let a = t.accent;
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let accent_buf = [
            b'#',
            HEX[(a.r >> 4) as usize], HEX[(a.r & 0xf) as usize],
            HEX[(a.g >> 4) as usize], HEX[(a.g & 0xf) as usize],
            HEX[(a.b >> 4) as usize], HEX[(a.b & 0xf) as usize],
        ];
        let accent = std::str::from_utf8(&accent_buf).unwrap();
        self.dll_plugins.set_host_str("host.accent", Some(accent));
        let lang = match self.state.cfg.general.language {
            asprena_core::config::Language::Ja => "ja",
            asprena_core::config::Language::En => "en",
        };
        self.dll_plugins.set_host_str("host.language", Some(lang));
    }

    pub(crate) fn wrist_menu_local(&self) -> Pose {
        let w = &self.state.cfg.wrist_menu;
        wrist_place::pose((w.offset_m, w.rotation_deg)).composed(&self.wrist_menu_shift())
    }

    /// The overlay sits above the configured point (the bar's centre) so the
    /// extras grow upwards.
    fn wrist_menu_shift(&self) -> Pose {
        let w = &self.state.cfg.wrist_menu;
        let shape = Shape::of(w.style);
        let up = shape.metres(w.width_m, shape.size.1 - shape.card) / 2.0;
        Pose::new(Vec3::new(0.0, up, 0.0), Quat::IDENTITY)
    }

    fn build_specs(&mut self, dt: f32) {
        let mut specs = Vec::new();
        if self.state.hmd_valid {
            self.deck.view_step = view_step(
                &self.state.hmd_pose,
                self.deck.view_step,
                self.state.cfg.input.lying_angle_deg,
            );
        }
        let opacity = self.state.cfg.appearance.overall_opacity;
        // Toasts and the tutorial follow overall opacity like everything
        // else, but never below this floor: a notification that cannot be
        // read is worse than one that ignores the dimming.
        let notice_alpha = opacity.clamp(0.35, 1.0);

        // Panels.
        for i in 0..self.state.cfg.panels.len() {
            if !self.state.panel_on_show(i) {
                continue;
            }
            let cfg = &self.state.cfg.panels[i];
            let (width_m, curvature, alpha, sort) = (cfg.width_m, cfg.curvature, cfg.opacity * opacity, cfg.sort_order);
            let key = format!("panel:{}", cfg.id);
            let Some(rt) = self.state.panels.get(i) else {
                continue;
            };
            let size = rt.surface_size;
            let world = self.panel_world(i);
            let height = width_m * size.1 as f32 / size.0.max(1) as f32;
            let plane = PanelPlane::new(world, width_m, height).with_curvature(curvature);
            if let Some(p) = self.state.panels.get_mut(i) {
                p.plane = plane;
            }
            specs.push(SurfaceSpec {
                id: SurfaceId::Panel(i),
                key,
                size,
                placement: Placement::Absolute(world),
                plane,
                width_m,
                curvature,
                alpha,
                sort,
                interactive: true,
            });
        }
        if specs.len() > 1 {
            // What is in front is on top. As far away as each other: as in the settings file.
            specs.sort_by_key(|s| s.sort);
            let planes: Vec<PanelPlane> = specs.iter().map(|s| s.plane).collect();
            let eye = self.hmd_or_default().position;
            // Worked out again when a panel moved, or the head by 3 cm.
            let known = &mut self.deck.draw_order;
            if known.1 != planes || known.0.distance(eye) > 0.03 {
                *known = (eye, planes, Vec::new());
                known.2 = asprena_core::math::draw_order(&known.1, eye);
            }
            for (s, &order) in specs.iter_mut().zip(&self.deck.draw_order.2) {
                // Nothing hides a UAC prompt.
                let uac = matches!((s.id, &self.uac_panel), (SurfaceId::Panel(i), Some(id)) if self.state.cfg.panels[i].id == *id);
                s.sort = if uac { 100 } else { order };
            }
        }

        // Keyboard.
        if self.state.keyboard_open {
            let world = match self.deck.kb_world {
                Some(p) => p,
                None => {
                    // Where the user last put it (relative to the deck),
                    // otherwise in front.
                    let saved = self.state.cfg.keyboard_pose.as_ref().and_then(pose_from_array);
                    let p = match saved {
                        Some(local) => self.anchor().composed(&local),
                        None => {
                            let d = self.state.cfg.keyboard.distance_m.clamp(0.3, 1.5);
                            self.spawn_in_front(0.38, d)
                        }
                    };
                    self.deck.kb_world = Some(p);
                    p
                }
            };
            // Larger PC layouts get wider (same key size), not smaller keys.
            let grow = crate::ui::keyboard_panel::width_factor(&self.state);
            let w = self.state.cfg.keyboard.width_m * grow;
            let size = ((KEYBOARD_SIZE.0 as f32 * grow).round() as u32, KEYBOARD_SIZE.1);
            specs.push(SurfaceSpec {
                id: SurfaceId::Keyboard,
                key: "keyboard".into(),
                size,
                placement: Placement::Absolute(world),
                plane: PanelPlane::new(
                    world,
                    w,
                    w * size.1 as f32 / size.0 as f32,
                )
                .with_curvature(self.state.cfg.keyboard.curvature),
                width_m: w,
                curvature: self.state.cfg.keyboard.curvature,
                alpha: self.state.cfg.keyboard.opacity * opacity,
                sort: 200,
                interactive: true,
            });
        } else {
            self.deck.kb_world = None;
        }

        // Settings.
        if self.state.settings_open {
            let world = match self.deck.settings_world {
                Some(p) => p,
                None => {
                    let p = self.spawn_in_front(0.08, 1.15);
                    self.deck.settings_world = Some(p);
                    p
                }
            };
            let w = self.state.cfg.settings_width_m.clamp(SETTINGS_WIDTH_M.0, SETTINGS_WIDTH_M.1) * SETTINGS_SIZE.0 as f32 / SETTINGS_FULL_WIDTH;
            specs.push(SurfaceSpec {
                id: SurfaceId::Settings,
                key: "settings".into(),
                size: SETTINGS_SIZE,
                placement: Placement::Absolute(world),
                plane: PanelPlane::new(
                    world,
                    w,
                    w * SETTINGS_SIZE.1 as f32 / SETTINGS_SIZE.0 as f32,
                ),
                width_m: w,
                curvature: 0.0,
                alpha: opacity,
                sort: 210,
                interactive: true,
            });
        } else {
            self.deck.settings_world = None;
        }

        // Wrist menu on the wrist.
        if self.state.wrist_menu_visible() {
            let (device, pose) = match self.state.cfg.wrist_menu.anchor {
                WristMenuAnchor::LeftHand => (self.state.left_device, self.state.left_device_pose),
                WristMenuAnchor::RightHand => (self.state.right_device, self.state.right_device_pose),
            };
            if let (Some(device), Some(pose)) = (device, pose) {
                let local = self.wrist_menu_local();
                let world = pose.composed(&local);
                let c = &self.state.cfg.wrist_menu;
                let shape = Shape::of(c.style);
                let [w, h] = [shape.size.0, shape.size.1].map(|pt| shape.metres(c.width_m, pt));
                specs.push(SurfaceSpec {
                    id: SurfaceId::WristMenu,
                    key: "wrist_menu".into(),
                    size: wrist_menu_size(c.style),
                    placement: Placement::Device(device, local),
                    plane: PanelPlane::new(world, w, h),
                    width_m: w,
                    curvature: 0.0,
                    alpha: c.opacity * opacity,
                    sort: 250,
                    interactive: true,
                });
            }
        }

        // Notifications follow the head lazily (or sit on the wrist menu).
        if !self.state.journal.toasts().is_empty() {
            let aspect = TOAST_SIZE.1 as f32 / TOAST_SIZE.0 as f32;
            let on_wrist = (self.state.cfg.notifications.toast_position == ToastPosition::WristMenu)
                .then(|| self.wrist_device())
                .flatten();
            let (w, world, placement) = match on_wrist {
                Some((device, pose)) => {
                    // Just above the wrist menu overlay.
                    let w = 0.16;
                    let wm = &self.state.cfg.wrist_menu;
                    let shape = Shape::of(wm.style);
                    let wm_h = shape.metres(wm.width_m, shape.size.1);
                    // (Above the open app, when there is one.)
                    let up = (wm_h + w * aspect) / 2.0 + 0.01;
                    let local = self
                        .wrist_menu_local()
                        .composed(&Pose::new(Vec3::new(0.0, up, 0.0), Quat::IDENTITY));
                    self.deck.follow.remove(&SurfaceId::Toast);
                    (w, pose.composed(&local), Placement::Device(device, local))
                }
                None => {
                    let offset = match self.state.cfg.notifications.toast_position {
                        ToastPosition::TopLeft => Vec3::new(-0.34, 0.16, -0.95),
                        ToastPosition::TopRight => Vec3::new(0.34, 0.16, -0.95),
                        ToastPosition::BottomLeft => Vec3::new(-0.34, -0.3, -0.95),
                        ToastPosition::BottomRight => Vec3::new(0.34, -0.3, -0.95),
                        ToastPosition::Top | ToastPosition::WristMenu => Vec3::new(0.0, 0.12, -0.95),
                    };
                    let world = self.follow_head(SurfaceId::Toast, offset, dt);
                    (0.42, world, Placement::Absolute(world))
                }
            };
            specs.push(SurfaceSpec {
                id: SurfaceId::Toast,
                key: "toasts".into(),
                size: TOAST_SIZE,
                placement,
                plane: PanelPlane::new(world, w, w * aspect),
                width_m: w,
                curvature: 0.0,
                alpha: notice_alpha,
                sort: 300,
                // In front of the face it lies between the hands and the game: pointing goes
                // through it, or the game would lose the trigger and grip.
                interactive: on_wrist.is_some(),
            });
        } else {
            self.deck.follow.remove(&SurfaceId::Toast);
        }


        if self.state.tutorial.active && self.deck.splash <= 0.0 {
            // Smaller and below the other hand, where it hides neither the panels nor the wrist menu.
            let (at, mut w) = if crate::ui::tutorial::steps_aside(&self.state) {
                let side = if self.state.cfg.wrist_menu.anchor == WristMenuAnchor::RightHand { -1.0 } else { 1.0 };
                (Vec3::new(0.25 * side, -0.22, -0.85), 0.42)
            } else {
                (Vec3::new(0.0, -0.05, -0.9), 0.55)
            };
            let mut world = self.follow_head(SurfaceId::Tutorial, at, dt);
            // In front of whatever is between it and the eyes, and smaller by as much: it looks the same.
            let eye = self.hmd_or_default().position;
            let h = w * TUTORIAL_SIZE.1 as f32 / TUTORIAL_SIZE.0 as f32;
            let nearer = [(0.0, 0.0), (-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)]
                .into_iter()
                .flat_map(|(x, y)| {
                    let to = world.transform_point(Vec3::new(x * w, y * h, 0.0)) - eye;
                    let far = to.length().max(0.01);
                    specs.iter().filter(|s| s.interactive).filter_map(move |s| Some(s.plane.intersect(eye, to / far)?.distance / far))
                })
                .fold(1.0, f32::min);
            if nearer < 1.0 {
                let k = (nearer * 0.9).max(0.35);
                (world.position, w) = (eye + (world.position - eye) * k, w * k);
            }
            specs.push(SurfaceSpec {
                id: SurfaceId::Tutorial,
                key: "tutorial".into(),
                size: TUTORIAL_SIZE,
                placement: Placement::Absolute(world),
                plane: PanelPlane::new(
                    world,
                    w,
                    w * TUTORIAL_SIZE.1 as f32 / TUTORIAL_SIZE.0 as f32,
                ),
                width_m: w,
                curvature: 0.0,
                alpha: notice_alpha,
                sort: 310,
                interactive: true,
            });
        } else {
            // As with the toasts: when it comes back it starts where the head is,
            // not where it was left, sliding in from across the room.
            self.deck.follow.remove(&SurfaceId::Tutorial);
        }
        // While the SteamVR menu is open everything steps aside (wrist menu too).
        // Supersampling: more pixels, same layout (the UI scale goes up too).
        let ss = self.state.cfg.appearance.render_scale;
        for s in &mut specs {
            if supersampled(s.id) {
                s.size = (
                    (s.size.0 as f32 * ss).round() as u32,
                    (s.size.1 as f32 * ss).round() as u32,
                );
            }
        }
        if self.state.dashboard_visible {
            specs.clear();
        }
        // Also with the SteamVR menu open: it mostly is when SteamVR starts.
        if self.deck.splash > 0.0 && (self.vr_live() || self.render_without_vr) && !self.hmd_standby() && self.state.hmd_valid {
            self.deck.splash -= dt.min(0.1);
            // Nearer than the SteamVR menu: it is drawn over the menu, so it must not be at or behind its depth.
            let world = self.follow_head(SurfaceId::Splash, Vec3::new(0.0, 0.0, -0.8), dt);
            let (size, w) = (crate::ui::splash::SIZE, 0.22);
            specs.push(SurfaceSpec {
                id: SurfaceId::Splash,
                key: "splash".into(),
                size,
                placement: Placement::Absolute(world),
                plane: PanelPlane::new(world, w, w * size.1 as f32 / size.0 as f32),
                width_m: w,
                curvature: 0.0,
                alpha: 1.0,
                sort: 320,
                interactive: false,
            });
        }
        self.deck.specs = specs;
    }

    fn surface_world(&self, target: GrabTarget) -> Option<Pose> {
        match target {
            GrabTarget::Panel(i) => (i < self.state.cfg.panels.len()).then(|| self.panel_world(i)),
            GrabTarget::Keyboard => self.deck.kb_world,
            GrabTarget::Settings => self.deck.settings_world,
            GrabTarget::WristMenu => self.wrist_device().map(|(_, p)| p.composed(&self.wrist_menu_local())),
            GrabTarget::Plugin(o) => self.deck.plugin_screens.get(&o).map(|s| s.0),
        }
    }

    fn set_surface_world(&mut self, target: GrabTarget, world: Pose) {
        match target {
            GrabTarget::Panel(i) if i < self.state.cfg.panels.len() => {
                let local = pose_inverse(&self.anchor()).composed(&world).composed(&pose_inverse(&self.bar_gap(i)));
                if let Some(p) = self.state.cfg.panels.get_mut(i) {
                    p.local_pose = Some(pose_to_array(&local));
                }
            }
            GrabTarget::Panel(_) => {}
            // Remembered relative to the deck, so it comes back where it
            // was put (and moves with the deck on Recenter).
            GrabTarget::Keyboard => {
                self.deck.kb_world = Some(world);
                let local = pose_inverse(&self.anchor()).composed(&world);
                self.state.cfg.keyboard_pose = Some(pose_to_array(&local));
            }
            // Not remembered: it opens in front of the user.
            GrabTarget::Settings => self.deck.settings_world = Some(world),
            GrabTarget::Plugin(o) => self.dll_plugins.move_screen(o, &world, 1.0),
            // Relative to the hand it sits on (see wrist_menu_local).
            GrabTarget::WristMenu => {
                let Some((_, hand)) = self.wrist_device() else {
                    return;
                };
                let local = pose_inverse(&hand).composed(&world);
                let base = local.composed(&pose_inverse(&self.wrist_menu_shift()));
                let w = &mut self.state.cfg.wrist_menu;
                (w.offset_m, w.rotation_deg) = wrist_place::place(&base);
                w.auto_place = false;
            }
        }
    }

    fn grab_target(&self, id: SurfaceId) -> Option<GrabTarget> {
        match id {
            SurfaceId::Panel(i) => {
                let locked = self.state.cfg.panels.get(i).map(|p| p.locked).unwrap_or(true);
                (!locked).then_some(GrabTarget::Panel(i))
            }
            SurfaceId::Keyboard => (!self.state.cfg.keyboard.locked).then_some(GrabTarget::Keyboard),
            SurfaceId::Settings => Some(GrabTarget::Settings),
            SurfaceId::WristMenu if self.state.wrist_menu_edit => Some(GrabTarget::WristMenu),
            SurfaceId::Plugin(o) if self.dll_plugins.movable(o) => Some(GrabTarget::Plugin(o)),
            _ => None,
        }
    }

    // ------------------------------------------------------------------
    // Input
    // ------------------------------------------------------------------

    /// Layout + pointers. Called once per tick after VR polling.
    pub fn deck_update(&mut self, dt: f32) {
        self.ensure_anchor();
        self.build_specs(dt);
        let toasts = self.state.journal.toasts().len();
        if toasts != self.deck.last_toast_count {
            self.deck.last_toast_count = toasts;
            self.deck.force_render = true;
        }
        self.update_hands(dt);
    }

    fn update_hands(&mut self, dt: f32) {
        let smoothing = self.state.cfg.input.pointer_smoothing;
        let eye = self.hmd_or_default().position;
        // Ray casts.
        for h in HANDS {
            let hi = hidx(h);
            let input = *self.state.vr_input.hand(h);
            let Some(pose) = input.pose else {
                self.deck.hands[hi].hit = None;
                self.deck.hands[hi].ray = None;
                continue;
            };
            let rt = &mut self.deck.hands[hi];
            rt.smoother.smoothing = smoothing.clamp(0.0, 0.9);
            let dir = rt.smoother.update(pose.forward());
            let origin = pose.position;
            rt.ray = Some((origin, dir));
            let mut best: Option<Hit> = None;
            let mut best_at: Option<(&SurfaceSpec, PanelHit)> = None;
            for spec in self.deck.specs.iter().filter(|s| s.interactive) {
                if let Some(hit) = spec.plane.intersect(origin, dir) {
                    if hit.distance < 0.02 {
                        continue;
                    }
                    if best_at.is_none_or(|b| goes_before((spec, hit), b, eye)) {
                        best_at = Some((spec, hit));
                        best = Some(Hit {
                            id: spec.id,
                            uv: glam::Vec2::new(hit.uv.x.clamp(0.0, 1.0), hit.uv.y.clamp(0.0, 1.0)),
                            distance: hit.distance,
                            size: spec.size,
                            width_m: spec.width_m,
                        });
                    }
                }
            }
            // Plugin screens (dllplugin), as shown last frame.
            for (o, (pose, w, aspect)) in &self.deck.plugin_screens {
                if *aspect <= 0.0 {
                    continue;
                }
                let plane = PanelPlane::new(*pose, *w, *w * *aspect);
                let Some(hit) = plane.intersect(origin, dir) else { continue };
                if hit.distance >= 0.02 && best.map(|b| hit.distance < b.distance).unwrap_or(true) {
                    best = Some(Hit {
                        id: SurfaceId::Plugin(*o),
                        uv: glam::Vec2::new(hit.uv.x.clamp(0.0, 1.0), hit.uv.y.clamp(0.0, 1.0)),
                        distance: hit.distance,
                        size: (0, 0),
                        width_m: *w,
                    });
                }
            }
            if best.map(|b| b.id) != self.deck.hands[hi].hit.map(|b| b.id) {
                log::debug!("ray {h:?} from {origin:.2?} towards {dir:.2?}: {:?}", best.map(|b| b.id));
            }
            self.deck.hands[hi].hit = best;
        }

        // Grabs (either hand, independent of the pointer).
        for h in HANDS {
            self.update_grab_for(h, dt);
        }
        for h in HANDS {
            self.offhand_gesture(h);
        }
        for h in HANDS {
            let input = *self.state.vr_input.hand(h);
            let rt = &mut self.deck.hands[hidx(h)];
            let edge = rt.trigger.update((!input.trigger_lost).then_some(input.click));
            rt.edge = edge;
            let held = rt.touch.holds() || (h == self.deck.active_hand && self.mouse_is_down());
            if edge == Edge::Lost && input.pose.is_some() && held {
                log::debug!("{h:?}: the trigger input went inactive while it held something, though the pose is good");
            }
        }

        for h in HANDS {
            self.touch_surfaces(h, dt);
        }
        let on = HANDS.map(|h| {
            let rt = &self.deck.hands[hidx(h)];
            rt.grab.is_none() && rt.hit.is_some_and(|h| has_mouse(h.id))
        });
        let pressed = HANDS.map(|h| self.deck.hands[hidx(h)].edge == Edge::Down);
        let active = mouse_hand(self.deck.active_hand, on, pressed, self.mouse_is_down());
        if active != self.deck.active_hand {
            self.release_mouse();
            self.deck.active_hand = active;
        }
        self.drive_mouse(dt);

        for h in HANDS {
            let hi = hidx(h);
            self.deck.hands[hi].prev_grab = self.state.vr_input.hand(h).grab;
        }
    }

    /// What the trigger is now.
    fn button_of(&self, h: Hand) -> Button {
        let input = self.state.vr_input.hand(h);
        if input.right_click && self.state.cfg.input.gestures.touch_right_click {
            Button::Secondary
        } else if input.middle_click {
            Button::Middle
        } else {
            Button::Primary
        }
    }
    /// What the stick of hand `h` would do in Asprena now; the rest is the VR game's.
    pub fn stick_use(&self, h: Hand) -> crate::vr::StickUse {
        let rt = &self.deck.hands[hidx(h)];
        if rt.grab.is_some() {
            let g = &self.state.cfg.input.gestures;
            return crate::vr::StickUse { x: g.held_stick_size, y: g.held_stick_distance, at_once: true };
        }
        let scrolls = rt.hit.is_some_and(|hit| match hit.id {
            id if has_mouse(id) => h == self.deck.active_hand,
            // Asked by place, not by hand: the screen sees the hand move only when it is drawn.
            id => self.surfaces.get(&id).is_some_and(|s| s.can_scroll_at(hit.pixel())),
        });
        crate::vr::StickUse { x: false, y: scrolls, at_once: false }
    }

    /// How fast the stick scrolls up, or down if that is set (1: all the way). 0 while its push is the game's.
    fn stick_of(&self, h: Hand) -> f32 {
        let y = scroll_of(self.state.vr_input.hand(h).stick[1]);
        match self.state.cfg.input.scroll_invert {
            _ if self.stick_owner[hidx(h)].is_games() => 0.0,
            true => -y,
            false => y,
        }
    }

    /// The pointer that hand `h` has on the surfaces both can use.
    fn touch_surfaces(&mut self, h: Hand, dt: f32) {
        let scroll = self.stick_of(h) * 900.0 * dt * self.state.cfg.input.scroll_speed;
        let button = self.button_of(h);
        let rt = &mut self.deck.hands[hidx(h)];
        let hit = rt.hit.filter(|h| rt.grab.is_none() && !has_mouse(h.id));
        let to = hit.and_then(|h| place_on(&mut self.surfaces, &h, self.state.cfg.appearance.render_scale));
        if rt.edge == Edge::Down {
            allow(&mut self.surfaces, hit, pointer_of(h));
        }
        let surfaces = &mut self.surfaces;
        let felt = rt.touch.go(pointer_of(h), to, Does { edge: rt.edge, button, scroll }, |id, e| {
            if let Some(s) = surfaces.get_mut(&id) {
                s.push(e);
            }
        });
        if felt.entered {
            self.haptic(h, 0.01, 200.0, 0.15);
        }
        if felt.pressed {
            self.haptic(h, 0.025, 140.0, 0.45);
        }
    }

    fn update_grab_for(&mut self, h: Hand, dt: f32) {
        let hi = hidx(h);
        let input = *self.state.vr_input.hand(h);
        let pressed = input.grab && !self.deck.hands[hi].prev_grab;
        let Some(hand_pose) = input.pose else {
            self.deck.hands[hi].grab = None;
            return;
        };
        let shortcuts = self.state.cfg.input.gestures.clone();
        // A grab held by a double grip ends with the next grip press.
        if pressed && self.deck.hands[hi].grab.map(|g| g.latched).unwrap_or(false) {
            self.deck.hands[hi].grab = None;
            self.deck.hands[hi].last_grip_press = None;
            self.haptic(h, 0.03, 160.0, 0.4);
            self.state.mark_dirty();
            self.deck.force_render = true;
            return;
        }
        let double_grip = pressed && {
            let window = Duration::from_millis(self.state.cfg.input.double_press_ms.max(250));
            let rt = &mut self.deck.hands[hi];
            let double = shortcuts.grip_twice_to_hold
                && rt.last_grip_press.map(|t| t.elapsed() <= window).unwrap_or(false);
            rt.last_grip_press = if double { None } else { Some(Instant::now()) };
            double
        };
        if pressed && self.deck.hands[hi].grab.is_none() {
            if let Some(hit) = self.deck.hands[hi].hit {
                if let Some(target) = self.grab_target(hit.id) {
                    // Another hand already holding it?
                    let taken = self.deck.hands[hidx(other(h))]
                        .grab
                        .map(|g| g.target == target)
                        .unwrap_or(false);
                    if let (false, Some(world)) = (taken, self.surface_world(target)) {
                        let offset = pose_inverse(&hand_pose).composed(&world);
                        self.deck.hands[hi].grab = Some(Grab {
                            target,
                            offset,
                            latched: double_grip,
                        });
                        if double_grip {
                            self.haptic(h, 0.08, 120.0, 0.7);
                        } else {
                            self.haptic(h, 0.04, 160.0, 0.5);
                        }
                    }
                } else if let SurfaceId::Panel(i) = hit.id {
                    if self.state.cfg.panels.get(i).map(|p| p.locked).unwrap_or(false) {
                        self.state.status(self.state.t("hud.panel_locked"));
                    }
                }
            }
        }
        let Some(mut g) = self.deck.hands[hi].grab else {
            return;
        };
        if !input.grab && !g.latched {
            self.deck.hands[hi].grab = None;
            self.state.mark_dirty();
            self.deck.force_render = true;
            return;
        }
        // Stick: up/down pushes/pulls along the ray, left/right resizes.
        let dz = InputConfig::STICK_DEADZONE;
        let s = input.stick;
        if s[1].abs() > dz + 0.05 && shortcuts.held_stick_distance {
            let d = g.offset.position;
            let len = d.length().max(0.05);
            let new_len = (len * (1.0 + s[1] * dt * 1.5)).clamp(0.15, 8.0);
            g.offset.position = d / len * new_len;
        }
        if s[0].abs() > dz + 0.15 && shortcuts.held_stick_size {
            let factor = 1.0 + s[0] * dt * 0.9;
            match g.target {
                GrabTarget::Panel(i) => {
                    if let Some(p) = self.state.cfg.panels.get_mut(i) {
                        p.width_m = (p.width_m * factor).clamp(PANEL_WIDTH_M.0, PANEL_WIDTH_M.1);
                    }
                }
                GrabTarget::Keyboard => {
                    let k = &mut self.state.cfg.keyboard;
                    k.width_m = (k.width_m * factor).clamp(KEYBOARD_WIDTH_M.0, KEYBOARD_WIDTH_M.1);
                }
                GrabTarget::Settings => {
                    let w = &mut self.state.cfg.settings_width_m;
                    *w = (*w * factor).clamp(SETTINGS_WIDTH_M.0, SETTINGS_WIDTH_M.1);
                }
                GrabTarget::WristMenu => {
                    let w = &mut self.state.cfg.wrist_menu.width_m;
                    *w = (*w * factor).clamp(WRIST_WIDTH_M.0, WRIST_WIDTH_M.1);
                }
                GrabTarget::Plugin(o) => {
                    if let Some(world) = self.surface_world(g.target) {
                        self.dll_plugins.move_screen(o, &world, factor);
                    }
                }
            }
        }
        self.deck.hands[hi].grab = Some(g);
        let world = hand_pose.composed(&g.offset);
        self.set_surface_world(g.target, world);
    }

    /// While the other hand holds a window, this hand's trigger acts on that
    /// window: one click pins it, two clicks lock it, holding removes it.
    /// The trigger is hidden from the pointer meanwhile, so it does not also
    /// click whatever this hand points at.
    fn offhand_gesture(&mut self, h: Hand) {
        let hi = hidx(h);
        let s = self.state.cfg.input.gestures.clone();
        let raw = self.state.vr_input.hand(h).click;
        let pressed = raw && !self.deck.hands[hi].prev_raw_click;
        self.deck.hands[hi].prev_raw_click = raw;
        let window = Duration::from_millis(self.state.cfg.input.double_press_ms.max(250));
        let hold = Duration::from_millis(self.state.cfg.input.remove_hold_ms.max(400));

        // A single click whose double-click window has passed: pin.
        if let Some((t, i)) = self.deck.hands[hi].offhand_pending {
            if t.elapsed() > window {
                self.deck.hands[hi].offhand_pending = None;
                if s.other_hand_pin {
                    self.offhand_pin(h, i);
                }
            }
        }

        let held_panel = match self.deck.hands[hidx(other(h))].grab.map(|g| g.target) {
            Some(GrabTarget::Panel(i)) => Some(i),
            _ => None,
        };
        if pressed && (s.other_hand_pin || s.other_hand_lock || s.other_hand_delete) {
            if let Some(i) = held_panel {
                self.deck.hands[hi].offhand_press = Some((Instant::now(), i));
                self.deck.hands[hi].offhand_mask = true;
            }
        }
        if let Some((t, i)) = self.deck.hands[hi].offhand_press {
            if raw {
                if s.other_hand_delete && t.elapsed() >= hold {
                    self.deck.hands[hi].offhand_press = None;
                    self.deck.hands[hi].offhand_pending = None;
                    self.other_hand_delete(h, i);
                }
            } else {
                self.deck.hands[hi].offhand_press = None;
                let pending = self.deck.hands[hi].offhand_pending.take();
                if !s.other_hand_lock {
                    if s.other_hand_pin {
                        self.offhand_pin(h, i);
                    }
                } else if pending.map(|(_, p)| p == i).unwrap_or(false) {
                    self.other_hand_lock(h, i);
                } else {
                    self.deck.hands[hi].offhand_pending = Some((Instant::now(), i));
                }
            }
        }
        if self.deck.hands[hi].offhand_mask {
            if raw {
                match h {
                    Hand::Left => self.state.vr_input.left.click = false,
                    Hand::Right => self.state.vr_input.right.click = false,
                }
            } else {
                self.deck.hands[hi].offhand_mask = false;
            }
        }
    }

    fn offhand_pin(&mut self, h: Hand, i: usize) {
        let Some(p) = self.state.cfg.panels.get_mut(i) else {
            return;
        };
        p.pinned = !p.pinned;
        let key = if p.pinned { "hud.offhand_pinned" } else { "hud.offhand_unpinned" };
        self.state.mark_dirty();
        self.state.status(self.state.t(key));
        self.haptic(h, 0.03, 200.0, 0.5);
        self.deck.force_render = true;
    }

    fn other_hand_lock(&mut self, h: Hand, i: usize) {
        let Some(p) = self.state.cfg.panels.get_mut(i) else {
            return;
        };
        p.locked = !p.locked;
        let locked = p.locked;
        let key = if locked { "hud.offhand_locked" } else { "hud.offhand_unlocked" };
        // A locked window cannot be moved: let go of it where it is.
        if locked {
            for g in self.deck.hands.iter_mut() {
                if g.grab.map(|g| g.target == GrabTarget::Panel(i)).unwrap_or(false) {
                    g.grab = None;
                }
            }
        }
        self.state.mark_dirty();
        self.state.status(self.state.t(key));
        self.haptic(h, 0.08, 260.0, 0.6);
        self.deck.force_render = true;
    }

    fn other_hand_delete(&mut self, h: Hand, i: usize) {
        let Some(id) = self.state.cfg.panels.get(i).map(|p| p.id.clone()) else {
            return;
        };
        for g in self.deck.hands.iter_mut() {
            g.grab = None;
        }
        self.state.push_action(crate::state::UiAction::RemovePanel(id));
        self.state.status(self.state.t("hud.offhand_removed"));
        self.haptic(h, 0.15, 90.0, 0.9);
        self.deck.force_render = true;
    }

    fn haptic(&mut self, hand: Hand, duration: f32, freq: f32, amp: f32) {
        let strength = self.state.cfg.input.vibration_strength;
        if strength <= 0.0 {
            return;
        }
        if let Some(vr) = &mut self.vr {
            vr.haptic(hand, duration, freq, (amp * strength).clamp(0.0, 1.0));
        }
    }

    /// A button of the mouse is down.
    fn mouse_is_down(&self) -> bool {
        self.deck.bar_touch.holds() || self.deck.desktop_button.is_some() || matches!(self.deck.plugin_ptr, Some((.., Some(_))))
    }

    /// The other hand takes the mouse. The press on a panel's bar does not count; windows and
    /// plugins know only the button, which has to come up.
    fn release_mouse(&mut self) {
        let surfaces = &mut self.surfaces;
        self.deck.bar_touch.cancel(Pointing::MOUSE, |id, e| {
            if let Some(s) = surfaces.get_mut(&id) {
                s.push(e);
            }
        });
        if let Some((o, uv, Some(b))) = self.deck.plugin_ptr {
            self.deck.plugin_ptr = Some((o, uv, None));
            self.send_plugin_pointer(o, crate::dllplugin::abi::ASP_POINTER_UP, uv, b, 0.0);
        }
        self.release_desktop();
    }
    /// Forgets the hands and what they hold, letting go of it first: Windows would keep the
    /// button, and Shift, Ctrl or Alt with it, down for every program.
    pub(crate) fn reset_deck(&mut self) {
        self.release_mouse();
        self.deck = DeckRt::default();
    }

    pub(crate) fn release_desktop(&mut self) {
        self.deck.desktop_rest = None;
        self.deck.desktop_press = None;
        self.deck.ghost_press = None;
        if let Some((b, mods)) = self.deck.desktop_button.take() {
            self.platform.mouse_button(b, mods, false);
        }
    }

    /// The mouse, by the hand that has it: panels and plugin screens.
    fn drive_mouse(&mut self, dt: f32) {
        let h = self.deck.active_hand;
        let rt = &self.deck.hands[hidx(h)];
        let hit = rt.hit.filter(|h| rt.grab.is_none() && has_mouse(h.id));
        let edge = rt.edge;
        let (pressed, released) = (edge == Edge::Down, matches!(edge, Edge::Up | Edge::Lost));
        let (button, stick_y) = (self.button_of(h), self.stick_of(h));

        let new_surface = hit.map(|h| h.id);
        let old_surface = self.state.pointer.surface;
        if old_surface != new_surface {
            if let Some(SurfaceId::Plugin(o)) = old_surface {
                self.plugin_pointer_leave(o);
            }
            if matches!(old_surface, Some(SurfaceId::Panel(_))) {
                self.deck.desktop_rest = None;
                if let Some((o, ..)) = self.deck.plugin_ptr.filter(|p| p.0 & PANEL_TARGET != 0) {
                    self.plugin_pointer_leave(o);
                }
                if !matches!(new_surface, Some(SurfaceId::Panel(_))) {
                    self.release_desktop();
                } else {
                    // Moving across panels: stop pinning to the first panel's press point
                    // while keeping `desktop_button` down so cross-monitor drag still works.
                    self.deck.desktop_press = None;
                    self.deck.ghost_press = None;
                }
            }
            if new_surface.is_some() {
                self.haptic(h, 0.01, 200.0, 0.15);
            }
            self.deck.force_render = true;
        }
        let bar = hit.filter(|h| matches!(h.id, SurfaceId::Panel(_)));
        let to = bar.and_then(|h| place_on(&mut self.surfaces, &h, self.state.cfg.appearance.render_scale));
        if pressed {
            allow(&mut self.surfaces, bar, Pointing::MOUSE);
        }
        let surfaces = &mut self.surfaces;
        self.deck.bar_touch.go(Pointing::MOUSE, to, Does { edge, button, scroll: 0.0 }, |id, e| {
            if let Some(s) = surfaces.get_mut(&id) {
                s.push(e);
            }
        });

        let p = &mut self.state.pointer;
        p.active = hit.is_some();
        p.surface = new_surface;
        p.panel = match new_surface {
            Some(SurfaceId::Panel(i)) => Some(i),
            _ => None,
        };
        let Some(hit) = hit else { return };
        p.uv = hit.uv;
        if pressed {
            self.haptic(h, 0.025, 140.0, 0.45);
        }
        match hit.id {
            SurfaceId::Plugin(o) => {
                let b = match button {
                    Button::Secondary => 1,
                    Button::Middle => 2,
                    _ => 0,
                };
                self.drive_plugin_screen(o, h, hit.uv, pressed, released, b, stick_y, dt);
            }
            SurfaceId::Panel(i) => self.drive_desktop(i, hit, pressed, released, button, stick_y, dt),
            _ => {}
        }
    }

    /// The active hand on a plugin screen: enter / move, trigger down / up (the button the
    /// touch chose), stick scrolling in wheel notches (10 a second at full tilt, as the app).
    #[allow(clippy::too_many_arguments)]
    fn drive_plugin_screen(&mut self, o: u64, h: Hand, uv: glam::Vec2, pressed: bool, released: bool, button: u32, scroll: f32, dt: f32) {
        use crate::dllplugin::abi::*;
        self.deck.plugin_hand = h;
        match self.deck.plugin_ptr {
            Some((cur, last, held)) if cur == o => {
                if last.distance(uv) > 1e-4 {
                    self.send_plugin_pointer(o, ASP_POINTER_MOVE, uv, held.unwrap_or(0), 0.0);
                }
                self.deck.plugin_ptr = Some((o, uv, held));
            }
            _ => {
                self.send_plugin_pointer(o, ASP_POINTER_ENTER, uv, 0, 0.0);
                self.deck.plugin_ptr = Some((o, uv, None));
            }
        }
        if pressed {
            self.send_plugin_pointer(o, ASP_POINTER_DOWN, uv, button, 0.0);
            self.deck.plugin_ptr = Some((o, uv, Some(button)));
        }
        if released {
            if let Some((_, _, Some(b))) = self.deck.plugin_ptr {
                self.send_plugin_pointer(o, ASP_POINTER_UP, uv, b, 0.0);
                self.deck.plugin_ptr = Some((o, uv, None));
            }
        }
        if scroll != 0.0 {
            self.send_plugin_pointer(o, ASP_POINTER_SCROLL, uv, 0, scroll * 10.0 * dt * self.state.cfg.input.scroll_speed);
        }
    }

    /// The pointer left plugin screen `o` (or input panel, PANEL_TARGET | id): a held button
    /// comes up first.
    fn plugin_pointer_leave(&mut self, o: u64) {
        use crate::dllplugin::abi::*;
        let Some((cur, uv, held)) = self.deck.plugin_ptr.take() else { return };
        if cur != o {
            return;
        }
        if let Some(b) = held {
            self.send_plugin_pointer(o, ASP_POINTER_UP, uv, b, 0.0);
        }
        self.send_plugin_pointer(o, ASP_POINTER_LEAVE, uv, 0, 0.0);
    }

    fn send_plugin_pointer(&self, o: u64, kind: crate::dllplugin::abi::AspPointerKind, uv: glam::Vec2, button: u32, scroll_y: f32) {
        let hand = match self.deck.plugin_hand {
            Hand::Left => 0,
            Hand::Right => 1,
        };
        let ev = crate::dllplugin::abi::AspPointerEvent { kind, hand, u: uv.x, v: uv.y, button, scroll_x: 0.0, scroll_y };
        if o & PANEL_TARGET != 0 {
            self.dll_plugins.panel_pointer(o as u32, &ev);
        } else {
            self.dll_plugins.pointer(o, &ev);
        }
    }

    /// Maps the pointer on a captured panel to the real desktop and injects
    /// mouse input there.
    #[allow(clippy::too_many_arguments)]
    fn drive_desktop(
        &mut self,
        i: usize,
        hit: Hit,
        pressed: bool,
        released: bool,
        button: Button,
        scroll: f32,
        dt: f32,
    ) {
        let Some(cfg) = self.state.cfg.panels.get(i).cloned() else {
            return;
        };
        let size_h = hit.size.1.max(1) as f32;
        let bar_frac = if cfg.show_bar {
            (PANEL_BAR_PX / size_h).min(0.5)
        } else {
            0.0
        };
        let over_ui = self
            .surfaces
            .get(&SurfaceId::Panel(i))
            .map(|s| s.own.wants_pointer())
            .unwrap_or(false);
        let holding = self.deck.desktop_button.is_some();
        if (hit.uv.y < bar_frac || over_ui) && !holding {
            if let Some(id) = self.dll_plugins.input_panel(&cfg.id) {
                self.plugin_pointer_leave(PANEL_TARGET | id as u64);
            }
            return;
        }
        let content_v = ((hit.uv.y - bar_frac) / (1.0 - bar_frac)).clamp(0.0, 1.0);
        let c = cfg.crop;
        let u = c.left + hit.uv.x * (1.0 - c.left - c.right);
        let v = c.top + content_v * (1.0 - c.top - c.bottom);
        if let Some(id) = self.dll_plugins.input_panel(&cfg.id) {
            if holding {
                self.release_desktop();
            }
            // A window the plugin draws itself: the ray goes to the plugin, not the cursor.
            let b = match button {
                Button::Secondary => 1,
                Button::Middle => 2,
                _ => 0,
            };
            let h = self.deck.active_hand;
            self.drive_plugin_screen(PANEL_TARGET | id as u64, h, glam::Vec2::new(u, v), pressed, released, b, scroll, dt);
            return;
        }
        // Only a real controller drives the real cursor: without SteamVR the
        // preview's still, made-up controllers would point at whatever panel
        // appears in front of them (a UAC prompt did) and move the mouse.
        if self.state.vr != crate::state::VrStatus::Connected {
            return;
        }
        let Some((x, y)) = self.platform.screen_point(&cfg.source, (u, v)) else {
            if released {
                self.release_desktop();
            }
            return;
        };
        // Click stabilisation: while a button is held, the cursor stays where
        // it was pressed until the pointer clearly moves (a drag), so hand
        // shake does not turn clicks into tiny drags.
        let pinned = match self.deck.desktop_press {
            Some((px, py, false)) => {
                let d = (((x - px) as f32).powi(2) + ((y - py) as f32).powi(2)).sqrt();
                if d > self.deck.desktop_slack {
                    self.deck.desktop_press = Some((px, py, true));
                    false
                } else {
                    true
                }
            }
            _ => false,
        };
        if let Some(first) = self.deck.cursor_hold {
            let moved = match first {
                None => {
                    self.deck.cursor_hold = Some(Some((x, y)));
                    false
                }
                Some((fx, fy)) => (((x - fx) as f32).powi(2) + ((y - fy) as f32).powi(2)).sqrt() > 14.0,
            };
            if moved || pressed {
                self.deck.cursor_hold = None;
            } else {
                return;
            }
        }
        // The second click of a double click goes where the first one went.
        let left = !matches!(button, Button::Secondary | Button::Middle);
        self.deck.desktop_rest = self.deck.desktop_rest.filter(|r| r.holds((x, y), Instant::now()) && (left || !pressed));
        let rest = self.deck.desktop_rest;
        let (x, y) = rest.map_or((x, y), |r| r.at);
        if pressed && rest.is_some() {
            // The mouse itself may have moved the cursor meanwhile.
            self.deck.desktop_last = None;
        }
        let shown = self.state.panels.get(i).map_or(0.0, |p| p.capture_size.0 as f32 * (1.0 - c.left - c.right));
        let slack = window_slack(hit.distance, shown / hit.width_m.max(0.01));
        // While it scrolls, a hand that shakes does not move the mouse: Windows' terminals
        // forget the parts of a notch they have whenever it moves, and programs that take the
        // mouse there would never get a whole one.
        let still = scroll != 0.0 && self.deck.desktop_last.is_some_and(|(lx, ly)| ((x - lx) as f32).hypot((y - ly) as f32) <= slack);
        if !pinned && !still && self.deck.desktop_last != Some((x, y)) {
            self.platform.mouse_move(x, y);
            self.deck.desktop_last = Some((x, y));
        }
        if pressed && self.deck.desktop_button.is_none() {
            self.deck.desktop_press = Some((x, y, false));
            self.deck.desktop_pressed_at = Some(Instant::now());
            self.deck.desktop_rest = None;
            // Windows drops Asprena's clicks on the stand-in for a window
            // that stopped responding; its buttons are pressed another way.
            self.deck.ghost_press = match button {
                Button::Secondary | Button::Middle => None,
                _ => self.platform.ghost_caption_button(x, y),
            };
            self.deck.desktop_slack = slack;
            if let CaptureSource::Window { hwnd, .. } = &cfg.source {
                self.platform.focus_window(*hwnd as isize);
            }
            let b = match button {
                Button::Secondary => 1,
                Button::Middle => 2,
                _ => 0,
            };
            let mods = crate::ui::keyboard_panel::take_click_mods(&mut self.state);
            // Their keys on the keyboard go dark.
            self.deck.force_render |= mods.any();
            self.platform.mouse_button(b, mods, true);
            self.deck.desktop_button = Some((b, mods));
            self.state.pressed_panel = Some(cfg.id.clone());
        }
        if released {
            let press = self.deck.desktop_press.take();
            if let Some((b, mods)) = self.deck.desktop_button.take() {
                self.platform.mouse_button(b, mods, false);
                // A click with the left button, not a drag.
                if let (0, Some((px, py, false)), Some(t)) = (b, press, self.deck.desktop_pressed_at) {
                    self.deck.desktop_rest = Some(crate::hands::Rest {
                        at: (px, py),
                        slack: self.deck.desktop_slack,
                        until: t + self.platform.double_click_time(),
                    });
                }
            }
            if let Some(g) = self.deck.ghost_press.take() {
                if self.platform.ghost_caption_button(x, y) == Some(g) {
                    self.platform.press_ghost_button(g);
                }
            }
        }
        if scroll != 0.0 {
            // Notches per second scale with the stick. Sent a third at a time,
            // usually one line: terminals add such parts up. Not smaller, as
            // some programs may drop what is less than a line.
            self.deck.desktop_scroll_acc += scroll * 10.0 * dt * self.state.cfg.input.scroll_speed;
            let notches = (self.deck.desktop_scroll_acc * 3.0).trunc() / 3.0;
            if notches != 0.0 {
                self.platform.mouse_scroll(notches);
                self.deck.desktop_scroll_acc -= notches;
            }
        } else {
            self.deck.desktop_scroll_acc = 0.0;
        }
    }

    // ------------------------------------------------------------------
    // Rendering
    // ------------------------------------------------------------------

    fn needs_render(&mut self, spec: &SurfaceSpec, now: Instant) -> Due {
        let force = self.deck.force_render;
        let half_second = self.state.now.unix_ms / 500;
        let frame = match spec.id {
            SurfaceId::Panel(i) => self.state.panels.get(i).map(|p| p.frame_counter).unwrap_or(0),
            _ => 0,
        };
        let (has_events, resized) = self.surfaces.get(&spec.id).map_or((true, true), |s| (!s.events.is_empty(), s.size != spec.size));
        let mark = self.deck.marks.entry(spec.id).or_default();
        let Some(last) = mark.last else {
            return Due::Yes;
        };
        if force || resized || mark.frame != frame || mark.repaint_at.is_some_and(|t| t <= now) {
            return Due::Yes;
        }
        // On the beat of the clock, so that its seconds are not late.
        if spec.id == SurfaceId::WristMenu {
            return match mark.half_second != half_second {
                true => Due::Yes,
                false if has_events => Due::Events,
                false => Due::No,
            };
        }
        let period = match spec.id {
            SurfaceId::Panel(_) => 1.0,
            SurfaceId::Settings | SurfaceId::Tutorial => 0.5,
            SurfaceId::Toast => 0.25,
            SurfaceId::Keyboard => 2.0,
            _ => 1.0,
        };
        if now.duration_since(last).as_secs_f32() >= period {
            Due::Yes
        } else if has_events {
            Due::Events
        } else {
            Due::No
        }
    }

    /// The surface's picture, and whether it was drawn now (not if nothing changed).
    fn render_spec(&mut self, spec: &SurfaceSpec, due: Due, now: Instant) -> (Option<RenderTexture>, bool) {
        let id = spec.id;
        let size = spec.size;
        let now_secs = self.state.now.timestamp_millis() as f64 / 1000.0;
        let ppp = surface_ppp(id, self.state.cfg.appearance.render_scale);
        let known = self.surfaces.remove(&id).or_else(|| {
            let s = self.own_ui.surface(id, size)?.with_ppp(ppp);
            Some(if matches!(id, SurfaceId::Keyboard | SurfaceId::Laser) { s.without_text_scale() } else { s })
        });
        let Some(mut surface) = known else {
            return (None, false);
        };
        surface.size = size;
        surface.ppp = ppp.max(0.5);
        // Where the hands point on it.
        let on_it = |rt: &&HandRt| rt.touch.is_on(id);
        let place = |hit: Hit| xy(hit.uv.x * size.0 as f32 / ppp, hit.uv.y * size.1 as f32 / ppp);
        let cursors: Vec<Xy> = self.deck.hands.iter().filter(on_it).filter_map(|rt| rt.hit.map(place)).collect();
        self.prof.enter(crate::profile::Stage::GuiBuild);
        let stays = due == Due::Events && surface.move_cursors(&cursors, now_secs);
        let repaint = (!stays).then(|| surface.build(&mut self.state, &cursors, now_secs));
        self.prof.enter(crate::profile::Stage::Draw);
        // Keyboard focus follows the surface with an active text field.
        if surface.own.wants_keyboard() {
            self.deck.focused = Some(id);
        } else if self.deck.focused == Some(id) {
            self.deck.focused = None;
        }
        let (background, crop, brightness, sharpness, top, smooth) = match id {
            SurfaceId::Panel(i) => {
                let p = &self.state.cfg.panels[i];
                let c = p.crop;
                let bg = self.state.panels[i]
                    .capture_frame
                    .as_ref()
                    .map(|f| f.to_render_image())
                    .unwrap_or(CaptureImage::None);
                (
                    bg,
                    [c.left, c.top, 1.0 - c.right, 1.0 - c.bottom],
                    p.brightness,
                    p.sharpness,
                    if p.show_bar { PANEL_BAR_PX } else { 0.0 },
                    p.antialias,
                )
            }
            _ => (CaptureImage::None, [0.0, 0.0, 1.0, 1.0], 1.0, 0.0, 0.0, false),
        };
        let frame_no = match id {
            SurfaceId::Panel(i) => self.state.panels.get(i).map(|p| p.frame_counter).unwrap_or(0),
            _ => 0,
        };
        let there = self.renderer.texture(&spec.key).is_some();
        self.state.wallpaper.upload(&mut self.renderer);
        let behind = Background { image: &background, crop, brightness, sharpness, top, smooth };
        let result = surface.own.draw(&spec.key, there, size, surface.ppp, Color::TRANSPARENT, Some((frame_no, behind)), |frame, atlas| {
            if id != SurfaceId::Splash {
                return self.renderer.render_gui(&spec.key, frame, atlas);
            }
            // Drawn once, so its picture is only there meanwhile.
            use crate::ui::splash::{picture, IMAGE, SIZE};
            self.renderer.set_image(IMAGE, SIZE.0, SIZE.1, &picture(&self.assets)?)?;
            let drawn = self.renderer.render_gui(&spec.key, frame, atlas);
            self.renderer.remove_image(IMAGE);
            drawn
        });
        let result = result.and_then(|drawn| {
            let texture = self.renderer.texture(&spec.key);
            Ok((texture.ok_or_else(|| anyhow::anyhow!("no texture"))?, drawn))
        });
        self.prof.enter(crate::profile::Stage::Submit);
        self.surfaces.insert(id, surface);
        let mark = self.deck.marks.entry(id).or_default();
        mark.frame = frame_no;
        if let Some(repaint) = repaint {
            mark.last = Some(now);
            mark.half_second = self.state.now.unix_ms / 500;
            mark.repaint_at = (repaint < Duration::from_secs(5)).then(|| now + repaint);
        }
        match result {
            Ok((t, drawn)) => {
                if drawn {
                    self.state.perf_counters.ui_renders += 1;
                }
                (Some(t), drawn)
            }
            Err(e) => {
                log::error!("render {}: {e}", spec.key);
                (None, false)
            }
        }
    }

    /// Renders what changed and updates every overlay. Called once per tick.
    pub fn deck_render(&mut self) {
        // Without SteamVR nobody sees these surfaces (the desktop window has
        // its own UI), so skip the work. The smoke test renders anyway.
        if self.vr.is_none() && !self.render_without_vr {
            self.deck.force_render = false;
            return;
        }
        let now = Instant::now();
        let mut specs = std::mem::take(&mut self.deck.specs);
        // A panel removed since the list was built (the other hand's delete,
        // the settings screen) must not be drawn by its old index: the last
        // panel's index is past the end, others point at a neighbour.
        {
            let (cfgs, rts) = (&self.state.cfg.panels, &self.state.panels);
            specs.retain(|s| match s.id {
                SurfaceId::Panel(i) => {
                    rts.get(i).is_some() && cfgs.get(i).is_some_and(|p| s.key.strip_prefix("panel:") == Some(p.id.as_str()))
                }
                _ => true,
            });
        }
        let dt = self
            .deck
            .last_render
            .map(|t| now.duration_since(t).as_secs_f32().min(0.1))
            .unwrap_or(0.0);
        self.deck.last_render = Some(now);
        let appearance = &self.state.cfg.appearance;
        let mode = appearance.open_animation;
        let secs = crate::anim::duration(appearance.motion_speed);
        let drawn = self
            .deck
            .animator
            .step(&specs, dt, secs, mode != PanelAnimation::None);
        let origin = self.wrist_origin();
        let mut shown: HashSet<String> = HashSet::new();
        for (base, e) in &drawn {
            // Closing ghosts keep their last image; only live specs render.
            let live = specs.iter().any(|s| s.key == base.key);
            let due = if live { self.needs_render(base, now) } else { Due::No };
            // Its picture was let go while hidden: drawn whole now.
            let due = if live && due == Due::No && self.renderer.texture(&base.key).is_none() { Due::Yes } else { due };
            let (tex, drawn) = if due != Due::No {
                self.render_spec(base, due, now)
            } else {
                (self.renderer.texture(&base.key), false)
            };
            // (It has nothing to do with the wrist.)
            let origin = origin.filter(|_| base.id != SurfaceId::Splash);
            let spec = &crate::anim::apply(base, *e, mode, origin);
            shown.insert(spec.key.clone());
            let Some(RenderTexture::D3d11(tex)) = tex else {
                continue;
            };
            let Some(vr) = &mut self.vr else {
                continue;
            };
            let fresh = !vr.has_overlay(&spec.key);
            if fresh {
                if let Err(e) = vr.ensure_overlay(&spec.key, &format!("Asprena {}", spec.key)) {
                    log::warn!("{e}");
                    continue;
                }
            }
            if drawn || fresh {
                if let Err(e) = vr.set_shared_texture(&spec.key, &tex) {
                    log::warn!("{e}");
                    // Try again with the next picture, even if it looks the same.
                    if let Some(s) = self.surfaces.get_mut(&base.id) {
                        s.own.forget();
                    }
                }
            }
            let _ = match spec.placement {
                Placement::Absolute(p) => vr.set_absolute_transform(&spec.key, &p),
                Placement::Device(d, p) => vr.set_tracked_device_transform(&spec.key, d, &p),
            };
            let _ = vr.set_width(&spec.key, spec.width_m);
            let _ = vr.set_curvature(&spec.key, spec.curvature);
            let _ = vr.set_alpha(&spec.key, spec.alpha);
            let _ = vr.set_sort_order(&spec.key, spec.sort);
            let _ = vr.set_visible(&spec.key, true);
        }
        self.let_go_of_unseen(&drawn, now);
        self.render_plugin_screens(&mut shown);
        self.render_lasers(&mut shown);
        if let Some(vr) = &mut self.vr {
            vr.hide_all_but(&shown);
        }
        self.deck.specs = specs;
        self.deck.force_render = false;
    }

    /// Lets go of the pictures (GPU textures, a few MB each) of surfaces not shown for
    /// [`LET_GO_AFTER`]: a closed settings screen, the panels and menus of a hidden deck. One
    /// shown again is drawn whole. The laser's picture stays (its overlays keep it).
    fn let_go_of_unseen(&mut self, drawn: &[(SurfaceSpec, f32)], now: Instant) {
        let used: HashSet<&str> = drawn.iter().map(|(s, _)| s.key.as_str()).collect();
        for key in self.renderer.target_keys() {
            if key == "laser" || used.contains(key.as_str()) {
                self.deck.unseen.remove(&key);
                continue;
            }
            let since = *self.deck.unseen.entry(key.clone()).or_insert(now);
            if now.duration_since(since) >= LET_GO_AFTER {
                if let Some(vr) = &mut self.vr {
                    vr.clear_texture(&key);
                }
                self.renderer.remove(&key);
                for s in self.surfaces.values_mut() {
                    if s.own.target_key() == key {
                        s.own.release_cache();
                    }
                }
                self.deck.unseen.remove(&key);
            }
        }
    }

    /// Shows the plugins' screens (dllplugin) as SteamVR overlays, and destroys the
    /// overlays of screens that are gone.
    fn render_plugin_screens(&mut self, shown: &mut HashSet<String>) {
        use crate::dllplugin::abi::*;
        use crate::dllplugin::{pose_from_ld, pose_to_ld};
        let screens = self.dll_plugins.screens();
        if self.vr.is_none() {
            return;
        }
        // Head, left hand, right hand: (SteamVR device, its pose).
        let devices = [
            self.state.hmd_valid.then_some((0u32, self.state.hmd_pose)),
            self.state.left_device.zip(self.state.left_device_pose),
            self.state.right_device.zip(self.state.right_device_pose),
        ];
        let prev = std::mem::take(&mut self.deck.plugin_screens);
        let mut keys = HashSet::new();
        // (SteamVR key, request, device it is fixed to with its offset)
        let mut placed: Vec<(String, AspLayoutRequest, Option<(u32, Pose)>)> = Vec::new();
        let mut aspects = HashMap::new();
        {
            let vr = self.vr.as_mut().unwrap();
            for s in &screens {
                let key = format!("plugin.{}", s.key);
                keys.insert(key.clone());
                let (Some(tex), Some(p)) = (&s.texture, s.placement) else {
                    continue;
                };
                if !s.visible {
                    continue;
                }
                let Some(offset) = pose_from_ld(&p.offset) else {
                    continue;
                };
                let (base, device) = match p.anchor {
                    ASP_ANCHOR_SPACE => (Some(Pose::default()), None),
                    ASP_ANCHOR_HEAD => (devices[0].map(|d| d.1), devices[0].map(|d| d.0)),
                    ASP_ANCHOR_LEFT_HAND => (devices[1].map(|d| d.1), devices[1].map(|d| d.0)),
                    ASP_ANCHOR_RIGHT_HAND => (devices[2].map(|d| d.1), devices[2].map(|d| d.0)),
                    // Last frame's pose of the other screen (one frame behind is fine for chains).
                    ASP_ANCHOR_OVERLAY => (prev.get(&p.anchor_overlay).map(|s| s.0), None),
                    _ => (None, None),
                };
                let Some(base) = base else {
                    continue;
                };
                let fresh = !vr.has_overlay(&key);
                if let Err(e) = vr.ensure_overlay(&key, &s.name) {
                    log::warn!("{e}");
                    continue;
                }
                if s.changed || fresh {
                    let copy = self.renderer.share_copy(&key, tex);
                    if let Err(e) = copy.and_then(|copy| vr.set_shared_texture(&key, &copy)) {
                        log::warn!("{e}");
                    }
                }
                aspects.insert(s.handle, (p.width_m, s.aspect));
                let resolved = pose_to_ld(&base.composed(&offset));
                placed.push((key, AspLayoutRequest { overlay: s.handle, placement: p, resolved }, device.map(|d| (d, offset))));
            }
        }
        // The layout plugin may move them (no borrow held: it may call back into the app).
        let reqs: Vec<AspLayoutRequest> = placed.iter().map(|(_, r, _)| *r).collect();
        let finals = self.dll_plugins.layout(&reqs);
        let vr = self.vr.as_mut().unwrap();
        for (i, (key, r, device)) in placed.into_iter().enumerate() {
            let asked = pose_from_ld(&r.resolved).unwrap_or_default();
            let pose = finals.as_ref().and_then(|f| pose_from_ld(&f[i])).unwrap_or(asked);
            // A layout plugin that moved it has the last word; otherwise what is fixed to the
            // head or a hand goes on that device, so SteamVR moves it with every frame it draws.
            let moved = pose.position.distance(asked.position) > 0.001 || pose.rotation.angle_between(asked.rotation) > 0.002;
            let _ = match device.filter(|_| !moved) {
                Some((d, local)) => vr.set_tracked_device_transform(&key, d, &local),
                None => vr.set_absolute_transform(&key, &pose),
            };
            let (width, aspect) = aspects[&r.overlay];
            let _ = vr.set_width(&key, width);
            let _ = vr.set_sort_order(&key, 150);
            let _ = vr.set_visible(&key, true);
            self.deck.plugin_screens.insert(r.overlay, (pose, width, aspect));
            shown.insert(key);
        }
        for gone in self.deck.plugin_keys.difference(&keys) {
            vr.destroy_overlay(gone);
            self.renderer.drop_shared(gone);
        }
        self.deck.plugin_keys = keys;
    }

    fn render_lasers(&mut self, shown: &mut HashSet<String>) {
        if self.vr.is_none() {
            return;
        }
        let hmd = self.hmd_or_default();
        let mut beams = Vec::new();
        for h in HANDS {
            let rt = &self.deck.hands[hidx(h)];
            let (Some(hit), Some((origin, dir))) = (rt.hit, rt.ray) else {
                continue;
            };
            let len = hit.distance.clamp(0.05, 10.0);
            // Pale is only a hand that does not have the mouse where one is needed.
            let active = h == self.deck.active_hand || !has_mouse(hit.id);
            beams.push((h, origin, dir, len, if active { 0.9 } else { 0.35 }));
        }
        if beams.is_empty() {
            return;
        }
        let tex = match self.renderer.texture("laser") {
            Some(t) => Some(t),
            None => {
                let spec = SurfaceSpec {
                    id: SurfaceId::Laser,
                    key: "laser".into(),
                    size: LASER_SIZE,
                    placement: Placement::Absolute(Pose::default()),
                    plane: PanelPlane::new(Pose::default(), 1.0, 0.01),
                    width_m: 1.0,
                    curvature: 0.0,
                    alpha: 1.0,
                    sort: 400,
                    interactive: false,
                };
                self.render_spec(&spec, Due::Yes, Instant::now()).0
            }
        };
        let Some(RenderTexture::D3d11(tex)) = tex else {
            return;
        };
        let Some(vr) = &mut self.vr else {
            return;
        };
        for (h, origin, dir, len, alpha) in beams {
            let key = match h {
                Hand::Left => "laser_left",
                Hand::Right => "laser_right",
            };
            let fresh = !vr.has_overlay(key);
            if vr.ensure_overlay(key, "Asprena laser").is_err() {
                continue;
            }
            if fresh {
                let _ = vr.set_shared_texture(key, &tex);
            }
            // The quad's X axis runs along the beam; its face turns to the eye.
            let mid = origin + dir * (len * 0.5);
            let to_eye = hmd.position - mid;
            let mut n = to_eye - dir * to_eye.dot(dir);
            if n.length_squared() < 1e-6 {
                n = dir.any_orthonormal_vector();
            }
            let z = n.normalize();
            let x = dir;
            let y = z.cross(x).normalize();
            let rot = Quat::from_mat3(&Mat3::from_cols(x, y, z)).normalize();
            let _ = vr.set_absolute_transform(key, &Pose::new(mid, rot));
            let _ = vr.set_width(key, len);
            let _ = vr.set_texel_aspect(key, laser_aspect(len));
            let _ = vr.set_alpha(key, alpha);
            let _ = vr.set_sort_order(key, 400);
            let _ = vr.set_visible(key, true);
            shown.insert(key.to_string());
        }
    }
}

/// The shape of the pixels of a beam's picture that keeps the beam equally thick.
fn laser_aspect(length_m: f32) -> f32 {
    length_m * LASER_SIZE.1 as f32 / LASER_SIZE.0 as f32 / LASER_THICK_M
}

/// Where a hand points on a surface, in its pixels; None: it was not drawn yet.
fn place_on(surfaces: &mut HashMap<SurfaceId, Surface>, hit: &Hit, render_scale: f32) -> Option<(SurfaceId, Xy)> {
    // The same scale as the size this hit was measured on (it changes while the supersampling
    // slider moves).
    surfaces.get_mut(&hit.id)?.ppp = surface_ppp(hit.id, render_scale).max(0.5);
    Some((hit.id, hit.pixel()))
}

/// The press that begins may stray as far as a hand shakes from there.
fn allow(surfaces: &mut HashMap<SurfaceId, Surface>, hit: Option<Hit>, pointer: Pointing) {
    let Some(hit) = hit else { return };
    if let Some(s) = surfaces.get_mut(&hit.id) {
        let per_metre = hit.size.0 as f32 / s.ppp / hit.width_m.max(0.01);
        s.own.allow(pointer, slack(hit.distance, per_metre));
    }
}

/// Marks a pointer target as a plugin's input panel (desktop_open_window_input) rather
/// than one of its screens: `PANEL_TARGET | panel id`. Screen handles stay below it.
const PANEL_TARGET: u64 = 1 << 63;

/// Whether the laser takes `a` and not `b`, where it meets both: the nearer one, unless the
/// other is drawn over that very spot, as seen from `eye`.
fn goes_before(a: (&SurfaceSpec, PanelHit), b: (&SurfaceSpec, PanelHit), eye: Vec3) -> bool {
    let a_nearer = a.1.distance < b.1.distance;
    let (near, far) = if a_nearer { (a, b) } else { (b, a) };
    let covered = far.0.sort > near.0.sort && far.0.plane.intersect(eye, (near.1.point - eye).normalize_or_zero()).is_some();
    a_nearer != covered
}

/// A stick tilted by `y`: from nothing at the edge of the dead zone, slow for a good part of the
/// way (to read along), to 1 all the way.
fn scroll_of(y: f32) -> f32 {
    let dead = InputConfig::STICK_DEADZONE;
    ((y.abs() - dead) / (1.0 - dead)).clamp(0.0, 1.0).powf(1.5).copysign(y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_further_the_stick_the_faster_it_scrolls() {
        let at = [0.0, 0.15, 0.2, 0.5, 0.75, 1.0].map(scroll_of);
        assert_eq!((at[0], at[1], at[5]), (0.0, 0.0, 1.0));
        assert!(at[2] > 0.0 && at[2] < 0.03 && at[3] < 0.3 && at[4] < 0.65, "{at:?}");
        assert_eq!(scroll_of(-0.5), -at[3]);
    }

    #[test]
    fn the_laser_takes_what_is_seen_there() {
        let spec = |x: f32, z: f32, sort| {
            let pose = Pose::new(Vec3::new(x, 1.6, z), Quat::IDENTITY);
            SurfaceSpec { id: SurfaceId::Panel(0), key: String::new(), size: (1, 1), placement: Placement::Absolute(pose), plane: PanelPlane::new(pose, 1.0, 1.0), width_m: 1.0, curvature: 0.0, alpha: 1.0, sort, interactive: true }
        };
        let eye = Vec3::new(0.0, 1.6, 0.0);
        let before = |a: &SurfaceSpec, b: &SurfaceSpec, from: Vec3, dir: Vec3| {
            let hit = |s: &SurfaceSpec| s.plane.intersect(from, dir.normalize()).unwrap();
            let first = goes_before((a, hit(a)), (b, hit(b)), eye);
            assert_ne!(first, goes_before((b, hit(b)), (a, hit(a)), eye));
            first
        };
        // The nearer one, drawn on top.
        assert!(before(&spec(0.0, -1.0, 1), &spec(0.0, -1.5, 0), eye, -Vec3::Z));
        // The farther one is drawn over it.
        assert!(!before(&spec(0.0, -1.0, 0), &spec(0.0, -1.01, 1), eye, -Vec3::Z));
        // Side by side as seen, but the laser comes from the side and meets both: the nearer.
        assert!(before(&spec(-0.6, -1.0, 0), &spec(1.0, -1.5, 1), Vec3::new(-1.3, 1.6, -0.5), Vec3::new(1.2, 0.0, -0.6)));
    }

    #[test]
    fn a_beam_is_as_thick_far_away_as_near() {
        for length in [0.3, 1.0, 5.0] {
            let high = length * LASER_SIZE.1 as f32 / LASER_SIZE.0 as f32 / laser_aspect(length);
            assert!((high - LASER_THICK_M).abs() < 1e-5, "{length} m: {high}");
        }
    }
}
