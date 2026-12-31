//! Write Asprena plugins in Rust.
//!
//! ```ignore
//! struct Hello;
//! impl asprena_plugin::Plugin for Hello {
//!     fn start(host: asprena_plugin::Host) -> Result<Self, String> {
//!         host.info("hello");
//!         Ok(Hello)
//!     }
//! }
//! asprena_plugin::export_plugin!(Hello);
//! ```
//! Build as a `cdylib` and put the DLL next to a `plugin.toml` (see docs/PLUGIN_API.md).
//! Every callback runs on the host's main thread.

pub mod abi;
pub mod wrist;

use std::ffi::c_void;

pub use glam;
pub use glam::{Quat, Vec3};

use abi::*;

/// A position and rotation (metres, standing space unless said otherwise).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub position: Vec3,
    pub rotation: Quat,
}

impl Pose {
    pub const IDENTITY: Pose = Pose { position: Vec3::ZERO, rotation: Quat::IDENTITY };
    pub fn new(position: Vec3, rotation: Quat) -> Self {
        Self { position, rotation }
    }
    /// `self` then `b` (b given in self's frame).
    pub fn compose(&self, b: &Pose) -> Pose {
        Pose::new(self.position + self.rotation * b.position, (self.rotation * b.rotation).normalize())
    }
    /// The pose that undoes this one: `p.compose(&p.inverse())` is the identity.
    pub fn inverse(&self) -> Pose {
        let r = self.rotation.inverse();
        Pose::new(r * -self.position, r)
    }
    /// "x y z qx qy qz qw", as the host's reserved settings give poses.
    pub fn parse(text: &str) -> Option<Pose> {
        let v: Vec<f32> = text.split_whitespace().map(|w| w.parse().ok()).collect::<Option<_>>()?;
        let [x, y, z, qx, qy, qz, qw] = v[..] else { return None };
        let q = Quat::from_xyzw(qx, qy, qz, qw);
        (v.iter().all(|f| f.is_finite()) && q.length_squared() > 0.5).then(|| Pose::new(Vec3::new(x, y, z), q.normalize()))
    }

    pub fn to_ld(&self) -> AspPose {
        AspPose {
            position: AspVec3 { x: self.position.x, y: self.position.y, z: self.position.z },
            rotation: AspQuat { x: self.rotation.x, y: self.rotation.y, z: self.rotation.z, w: self.rotation.w },
        }
    }
    pub fn from_ld(p: &AspPose) -> Pose {
        Pose::new(
            Vec3::new(p.position.x, p.position.y, p.position.z),
            Quat::from_xyzw(p.rotation.x, p.rotation.y, p.rotation.z, p.rotation.w),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    Space,
    Head,
    LeftHand,
    RightHand,
    /// Relative to another of this plugin's screens.
    Screen(Screen),
}

/// Where a screen should go. The layout plugin has the last word.
#[derive(Debug, Clone, Copy)]
pub struct Placement {
    pub anchor: Anchor,
    pub offset: Pose,
    pub width_m: f32,
}

impl Placement {
    fn to_ld(self) -> AspPlacement {
        let (anchor, anchor_overlay) = match self.anchor {
            Anchor::Space => (ASP_ANCHOR_SPACE, 0),
            Anchor::Head => (ASP_ANCHOR_HEAD, 0),
            Anchor::LeftHand => (ASP_ANCHOR_LEFT_HAND, 0),
            Anchor::RightHand => (ASP_ANCHOR_RIGHT_HAND, 0),
            Anchor::Screen(s) => (ASP_ANCHOR_OVERLAY, s.0),
        };
        AspPlacement { anchor, anchor_overlay, offset: self.offset.to_ld(), width_m: self.width_m }
    }

    fn from_ld(p: &AspPlacement) -> Self {
        let anchor = match p.anchor {
            ASP_ANCHOR_HEAD => Anchor::Head,
            ASP_ANCHOR_LEFT_HAND => Anchor::LeftHand,
            ASP_ANCHOR_RIGHT_HAND => Anchor::RightHand,
            ASP_ANCHOR_OVERLAY => Anchor::Screen(Screen(p.anchor_overlay)),
            _ => Anchor::Space,
        };
        Placement { anchor, offset: Pose::from_ld(&p.offset), width_m: p.width_m }
    }
}

/// One of this plugin's screens (an overlay in VR).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Screen(pub AspOverlay);

/// A registered action (what triggers it is up to the user's binding table).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Action(pub AspAction);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hand {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerKind {
    Enter,
    Move,
    Leave,
    /// 0 primary, 1 secondary, 2 middle.
    Down(u32),
    Up(u32),
    /// Wheel notches.
    Scroll(f32, f32),
}

/// A controller ray on one of this plugin's screens. (u, v) run 0..1 from the top-left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerEvent {
    pub kind: PointerKind,
    pub hand: Hand,
    pub u: f32,
    pub v: f32,
}

impl PointerEvent {
    pub fn from_ld(e: &AspPointerEvent) -> Option<Self> {
        let kind = match e.kind {
            ASP_POINTER_ENTER => PointerKind::Enter,
            ASP_POINTER_MOVE => PointerKind::Move,
            ASP_POINTER_LEAVE => PointerKind::Leave,
            ASP_POINTER_DOWN => PointerKind::Down(e.button),
            ASP_POINTER_UP => PointerKind::Up(e.button),
            ASP_POINTER_SCROLL => PointerKind::Scroll(e.scroll_x, e.scroll_y),
            _ => return None,
        };
        let hand = if e.hand == 1 { Hand::Right } else { Hand::Left };
        Some(Self { kind, hand, u: e.u, v: e.v })
    }
}

/// An error code from the host (ASP_ERR_*).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostError(pub AspResult);

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let what = match self.0 {
            ASP_ERR_INVALID => "invalid argument",
            ASP_ERR_NOT_FOUND => "not found",
            ASP_ERR_DENIED => "denied (declare it in plugin.toml)",
            ASP_ERR_UNAVAILABLE => "unavailable right now",
            ASP_ERR_TOO_SMALL => "buffer too small",
            ASP_ERR_BUSY => "taken by another plugin",
            _ => "error",
        };
        write!(f, "{what} ({})", self.0)
    }
}

fn check(r: AspResult) -> Result<(), HostError> {
    if r == ASP_OK {
        Ok(())
    } else {
        Err(HostError(r))
    }
}

fn s(v: &str) -> AspStr {
    AspStr { ptr: v.as_ptr(), len: v.len() }
}

/// The host's functions. Copy it freely; valid until the plugin's `stop` returns.
#[derive(Clone, Copy)]
pub struct Host {
    raw: *const AspHost,
}

impl Host {
    fn h(&self) -> &AspHost {
        unsafe { &*self.raw }
    }

    pub fn log(&self, level: AspLogLevel, msg: &str) {
        unsafe { (self.h().log)(self.h().host_data, level, s(msg)) }
    }
    pub fn info(&self, msg: &str) {
        self.log(3, msg)
    }
    pub fn warn(&self, msg: &str) {
        self.log(2, msg)
    }
    pub fn error(&self, msg: &str) {
        self.log(1, msg)
    }

    /// Seconds since the host started.
    pub fn time(&self) -> f64 {
        unsafe { (self.h().time_seconds)(self.h().host_data) }
    }

    pub fn setting(&self, name: &str) -> Option<String> {
        let mut buf = vec![0u8; 256];
        loop {
            let mut len = buf.len();
            let r = unsafe { (self.h().setting_get)(self.h().host_data, s(name), buf.as_mut_ptr(), &mut len) };
            match r {
                ASP_OK => {
                    buf.truncate(len);
                    return Some(String::from_utf8_lossy(&buf).into_owned());
                }
                ASP_ERR_TOO_SMALL => buf.resize(len, 0),
                _ => return None,
            }
        }
    }

    pub fn set_setting(&self, name: &str, value: &str) -> Result<(), HostError> {
        check(unsafe { (self.h().setting_set)(self.h().host_data, s(name), s(value)) })
    }

    /// `default_binding` such as "right/b/double" ("" for none).
    pub fn register_action(&self, id: &str, display_name: &str, default_binding: &str) -> Option<Action> {
        let a = unsafe { (self.h().action_register)(self.h().host_data, s(id), s(display_name), s(default_binding)) };
        (a != 0).then_some(Action(a))
    }

    /// `key`: a-z, 0-9, '.', '_' or '-', unique within the plugin.
    pub fn create_screen(&self, key: &str, display_name: &str) -> Option<Screen> {
        let o = unsafe { (self.h().overlay_create)(self.h().host_data, s(key), s(display_name)) };
        (o != 0).then_some(Screen(o))
    }

    pub fn destroy_screen(&self, screen: Screen) {
        unsafe { (self.h().overlay_destroy)(self.h().host_data, screen.0) }
    }

    /// Tightly packed RGBA8, premultiplied alpha, top row first.
    pub fn set_pixels(&self, screen: Screen, rgba: &[u8], width: u32, height: u32) -> Result<(), HostError> {
        if rgba.len() != width as usize * height as usize * 4 {
            return Err(HostError(ASP_ERR_INVALID));
        }
        check(unsafe {
            (self.h().overlay_set_pixels)(self.h().host_data, screen.0, rgba.as_ptr(), width, height, width * 4)
        })
    }

    pub fn show(&self, screen: Screen, visible: bool) -> Result<(), HostError> {
        check(unsafe { (self.h().overlay_show)(self.h().host_data, screen.0, visible as i32) })
    }

    pub fn place(&self, screen: Screen, placement: Placement) -> Result<(), HostError> {
        let p = placement.to_ld();
        check(unsafe { (self.h().overlay_request_placement)(self.h().host_data, screen.0, &p) })
    }

    fn has_grabbing(&self) -> bool {
        self.h().size as usize >= std::mem::offset_of!(AspHost, overlay_get_placement) + 8
    }

    /// The user can grab this screen and move and resize it while it is placed in
    /// [`Anchor::Space`]; [`Host::placement`] then gives the new place. UNAVAILABLE on
    /// hosts older than this function.
    pub fn set_grabbable(&self, screen: Screen, on: bool) -> Result<(), HostError> {
        if !self.has_grabbing() {
            return Err(HostError(ASP_ERR_UNAVAILABLE));
        }
        check(unsafe { (self.h().overlay_set_grabbable)(self.h().host_data, screen.0, on as i32) })
    }

    /// Where a screen is placed now: as last asked with [`Host::place`], or as the user moved it.
    pub fn placement(&self, screen: Screen) -> Option<Placement> {
        if !self.has_grabbing() {
            return None;
        }
        let mut p = Placement { anchor: Anchor::Space, offset: Pose::IDENTITY, width_m: 1.0 }.to_ld();
        let r = unsafe { (self.h().overlay_get_placement)(self.h().host_data, screen.0, &mut p) };
        (r == ASP_OK).then(|| Placement::from_ld(&p))
    }

    /// Shows monitor `index` as a desktop panel; returns its id.
    pub fn open_desktop_panel(&self, monitor: u32, placement: Placement) -> Result<u32, HostError> {
        let p = placement.to_ld();
        let mut id = 0;
        check(unsafe { (self.h().desktop_open_panel)(self.h().host_data, monitor, &p, &mut id) })?;
        Ok(id)
    }

    /// True when the host has the window functions (desktop_list_windows and after).
    fn has_windows(&self) -> bool {
        self.h().size as usize >= std::mem::offset_of!(AspHost, desktop_open_window) + 8
    }

    /// Windows a panel can show, with their titles (empty on hosts without the functions).
    pub fn windows(&self) -> Vec<(u64, String)> {
        if !self.has_windows() {
            return Vec::new();
        }
        let mut list = vec![0u64; 64];
        loop {
            let mut n = list.len();
            match unsafe { (self.h().desktop_list_windows)(self.h().host_data, list.as_mut_ptr(), &mut n) } {
                ASP_OK => {
                    list.truncate(n);
                    break;
                }
                ASP_ERR_TOO_SMALL if n > list.len() => list.resize(n, 0),
                _ => return Vec::new(),
            }
        }
        list.into_iter().filter_map(|w| Some((w, self.window_title(w)?))).collect()
    }

    /// A window's title (None when it is gone).
    pub fn window_title(&self, window: u64) -> Option<String> {
        if !self.has_windows() {
            return None;
        }
        let mut buf = vec![0u8; 256];
        loop {
            let mut len = buf.len();
            match unsafe { (self.h().desktop_window_title)(self.h().host_data, window, buf.as_mut_ptr(), &mut len) } {
                ASP_OK => {
                    buf.truncate(len);
                    return Some(String::from_utf8_lossy(&buf).into_owned());
                }
                ASP_ERR_TOO_SMALL => buf.resize(len, 0),
                _ => return None,
            }
        }
    }

    /// Like [`Host::open_desktop_panel`], for one window (from [`Host::windows`]).
    pub fn open_window_panel(&self, window: u64, placement: Placement) -> Result<u32, HostError> {
        if !self.has_windows() {
            return Err(HostError(ASP_ERR_UNAVAILABLE));
        }
        let p = placement.to_ld();
        let mut id = 0;
        check(unsafe { (self.h().desktop_open_window)(self.h().host_data, window, &p, &mut id) })?;
        Ok(id)
    }

    /// Like [`Host::open_window_panel`], but the ray on the panel does not move the desktop
    /// cursor: it comes to [`Plugin::panel_pointer`] instead. For a window the plugin draws
    /// itself (off screen). Not kept in profiles.
    pub fn open_window_input_panel(&self, window: u64, placement: Placement) -> Result<u32, HostError> {
        let p = placement.to_ld();
        let mut id = 0;
        check(unsafe { (self.h().desktop_open_window_input)(self.h().host_data, window, &p, &mut id) })?;
        Ok(id)
    }

    pub fn close_desktop_panel(&self, id: u32) -> Result<(), HostError> {
        check(unsafe { (self.h().desktop_close_panel)(self.h().host_data, id) })
    }

    /// Cut fractions off a panel this plugin opened: `[left, top, right, bottom]`.
    pub fn crop_desktop_panel(&self, id: u32, crop: [f32; 4]) -> Result<(), HostError> {
        let [l, t, r, b] = crop;
        check(unsafe { (self.h().desktop_crop_panel)(self.h().host_data, id, l, t, r, b) })
    }

    /// A locked panel does not move when grabbed.
    pub fn lock_desktop_panel(&self, id: u32, locked: bool) -> Result<(), HostError> {
        check(unsafe { (self.h().desktop_lock_panel)(self.h().host_data, id, locked as i32) })
    }

    /// Needs `input_send = true` in plugin.toml.
    pub fn send_text(&self, text: &str) -> Result<(), HostError> {
        check(unsafe { (self.h().input_send_text)(self.h().host_data, s(text)) })
    }

    /// Windows virtual-key code. Needs `input_send = true` in plugin.toml.
    pub fn send_key(&self, vk: u32, down: bool) -> Result<(), HostError> {
        check(unsafe { (self.h().input_send_key)(self.h().host_data, vk, down as i32) })
    }

    /// A key by set-1 scan code (`extended`: E0-prefixed), like a hardware keyboard:
    /// the active layout and IME apply. Needs `input_send = true` in plugin.toml.
    pub fn send_scan(&self, scan: u32, extended: bool, down: bool) -> Result<(), HostError> {
        check(unsafe { (self.h().input_send_scan)(self.h().host_data, scan, extended as i32, down as i32) })
    }

    /// Become (or stop being) the post-processor of every desktop panel: [`Plugin::filter`]
    /// then gets each new frame. Fails with BUSY when another plugin already is.
    pub fn set_filter(&self, on: bool) -> Result<(), HostError> {
        check(unsafe { (self.h().desktop_set_filter)(self.h().host_data, on as i32) })
    }

    /// Opens the settings page as a VR panel in front of the user. UNAVAILABLE on hosts
    /// older than this function.
    pub fn open_settings(&self) -> Result<(), HostError> {
        if (self.h().size as usize) < std::mem::offset_of!(AspHost, settings_open) + 8 {
            return Err(HostError(ASP_ERR_UNAVAILABLE));
        }
        check(unsafe { (self.h().settings_open)(self.h().host_data) })
    }

    /// Shows an Asprena notification (toast and the wrist menu's list). `accent`: 0xRRGGBB.
    #[allow(clippy::too_many_arguments)]
    pub fn notify(&self, kind: i32, title: &str, body: &str, app_name: &str, icon_file: &str, sound_file: &str, duration_s: f32, sound_volume: f32, accent: Option<u32>) -> Result<(), HostError> {
        if (self.h().size as usize) < std::mem::offset_of!(AspHost, notify) + 8 {
            return Err(HostError(ASP_ERR_UNAVAILABLE));
        }
        let n = AspNotification {
            size: std::mem::size_of::<AspNotification>() as u32,
            kind,
            title: s(title),
            body: s(body),
            app_name: s(app_name),
            icon_file: s(icon_file),
            sound_file: s(sound_file),
            duration_s,
            sound_volume,
            accent: accent.map_or(-1, |a| (a & 0xFF_FFFF) as i32),
        };
        check(unsafe { (self.h().notify)(self.h().host_data, &n) })
    }

    /// Plays a sound: "notification", "key_press", or a file (relative to the plugin's folder,
    /// or absolute). `volume` 0..1.
    pub fn play_sound(&self, name: &str, volume: f32) -> Result<(), HostError> {
        if (self.h().size as usize) < std::mem::offset_of!(AspHost, sound_play) + 8 {
            return Err(HostError(ASP_ERR_UNAVAILABLE));
        }
        check(unsafe { (self.h().sound_play)(self.h().host_data, s(name), volume) })
    }

    fn has(&self, end: usize) -> bool {
        (self.h().size as usize) >= end
    }

    /// Lists a plugin this one runs on the settings page (see the header's `hosted_set`):
    /// `manifest` is plugin.toml's shape without `abi` and `dll`.
    pub fn hosted_set(&self, manifest: &str) -> Result<(), HostError> {
        if !self.has(std::mem::offset_of!(AspHost, hosted_set) + 8) {
            return Err(HostError(ASP_ERR_UNAVAILABLE));
        }
        check(unsafe { (self.h().hosted_set)(self.h().host_data, s(manifest)) })
    }

    /// Running or not, and an error (empty: none), for a hosted plugin.
    pub fn hosted_state(&self, id: &str, running: bool, error: &str) -> Result<(), HostError> {
        if !self.has(std::mem::offset_of!(AspHost, hosted_state) + 8) {
            return Err(HostError(ASP_ERR_UNAVAILABLE));
        }
        check(unsafe { (self.h().hosted_state)(self.h().host_data, s(id), running as i32, s(error)) })
    }

    /// A log line for a hosted plugin.
    pub fn hosted_log(&self, id: &str, level: AspLogLevel, msg: &str) -> Result<(), HostError> {
        if !self.has(std::mem::offset_of!(AspHost, hosted_log) + 8) {
            return Err(HostError(ASP_ERR_UNAVAILABLE));
        }
        check(unsafe { (self.h().hosted_log)(self.h().host_data, s(id), level, s(msg)) })
    }

    /// Shows Asprena's keyboard pinned in front of the user, its keys going to the VR
    /// game (`false` puts it away). Ignored while another plugin has it shown.
    pub fn keyboard_show(&self, show: bool) -> Result<(), HostError> {
        if !self.has(std::mem::offset_of!(AspHost, keyboard_show) + 8) {
            return Err(HostError(ASP_ERR_UNAVAILABLE));
        }
        check(unsafe { (self.h().keyboard_show)(self.h().host_data, show as i32) })
    }

    /// Hides every desktop panel except pinned ones, or shows them again in front of the
    /// user (as the user's own button does). [`Host::panels_hidden`] tells which it is now.
    pub fn toggle_panels(&self) -> Result<(), HostError> {
        if (self.h().size as usize) < std::mem::offset_of!(AspHost, desktop_toggle_panels) + 8 {
            return Err(HostError(ASP_ERR_UNAVAILABLE));
        }
        check(unsafe { (self.h().desktop_toggle_panels)(self.h().host_data) })
    }

    /// The user has the desktop panels hidden.
    pub fn panels_hidden(&self) -> bool {
        self.setting("host.hidden").as_deref() == Some("true")
    }

    /// Where new things open: at the head, turned the way the user faces; level, or facing
    /// straight up or down when the user lies down. Put things at an offset in front (-Z).
    pub fn view(&self) -> Option<Pose> {
        if let Some(p) = self.setting("host.view").as_deref().and_then(Pose::parse) {
            return Some(p);
        }
        let head = self.pose(Anchor::Head)?;
        let f = head.rotation * Vec3::NEG_Z;
        Some(Pose::new(head.position, Quat::from_rotation_y(f32::atan2(-f.x, -f.z))))
    }

    /// Controller battery, 0..1 (None when unknown).
    pub fn battery(&self, hand: Hand) -> Option<f32> {
        let mut v = 0.0f32;
        let r = unsafe { (self.h().vr_get_battery)(self.h().host_data, hand as AspHand, &mut v) };
        (r == ASP_OK).then_some(v)
    }

    /// The monitors (index, desktop rectangle, primary or not).
    pub fn monitors(&self) -> Vec<AspMonitor> {
        let mut list = vec![AspMonitor::default(); 8];
        loop {
            let mut n = list.len();
            let r = unsafe { (self.h().desktop_list_monitors)(self.h().host_data, list.as_mut_ptr(), &mut n) };
            match r {
                ASP_OK => {
                    list.truncate(n);
                    return list;
                }
                ASP_ERR_TOO_SMALL if n > list.len() => list.resize(n, AspMonitor::default()),
                _ => return Vec::new(),
            }
        }
    }

    /// Head or hand pose (None while not tracked or SteamVR is not running).
    pub fn pose(&self, which: Anchor) -> Option<Pose> {
        let a = match which {
            Anchor::Space => return Some(Pose::IDENTITY),
            Anchor::Head => ASP_ANCHOR_HEAD,
            Anchor::LeftHand => ASP_ANCHOR_LEFT_HAND,
            Anchor::RightHand => ASP_ANCHOR_RIGHT_HAND,
            Anchor::Screen(_) => return None,
        };
        let mut out = Pose::IDENTITY.to_ld();
        let r = unsafe { (self.h().vr_get_pose)(self.h().host_data, a, &mut out) };
        (r == ASP_OK).then(|| Pose::from_ld(&out))
    }
}

/// A plugin. Only `start` is required.
pub trait Plugin: Sized + 'static {
    fn start(host: Host) -> Result<Self, String>;
    fn stop(&mut self) {}
    fn frame(&mut self, _dt: f64) {}
    fn action(&mut self, _action: Action, _pressed: bool) {}
    /// Post-processing, after [`Host::set_filter`]: draw desktop panel `panel`'s frame
    /// `src` into `dst` (both `ID3D11Texture2D*` on the host's device, same size, BGRA;
    /// `src` is a shader resource, `dst` a render target). Do not keep the pointers.
    fn filter(&mut self, _panel: u32, _src: *mut c_void, _dst: *mut c_void) {}
    fn pointer(&mut self, _screen: Screen, _event: &PointerEvent) {}
    /// The ray on a desktop panel opened with [`Host::open_window_input_panel`]: (u, v)
    /// across the whole window.
    fn panel_pointer(&mut self, _panel: u32, _event: &PointerEvent) {}
    /// The user changed a hosted plugin ([`Host::hosted_set`]): `what` is
    /// [`ASP_HOSTED_SETTINGS`](abi::ASP_HOSTED_SETTINGS), [`ASP_HOSTED_RESTART`](abi::ASP_HOSTED_RESTART)
    /// or [`ASP_HOSTED_APPROVE`](abi::ASP_HOSTED_APPROVE).
    fn hosted_changed(&mut self, _id: &str, _what: i32) {}
}

#[doc(hidden)]
pub struct Instance<T> {
    host: Host,
    plugin: Option<T>,
}

#[doc(hidden)]
pub mod __rt {
    use super::*;

    unsafe fn inst<'a, T>(d: PluginData) -> &'a mut Instance<T> {
        &mut *(d as *mut Instance<T>)
    }

    /// Runs `f`, turning a panic into an error log instead of unwinding into the host.
    fn guard<R>(host: Host, what: &str, f: impl FnOnce() -> R) -> Option<R> {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
            Ok(r) => Some(r),
            Err(e) => {
                let msg = e
                    .downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| e.downcast_ref::<String>().cloned())
                    .unwrap_or_default();
                host.error(&format!("panic in {what}: {msg}"));
                None
            }
        }
    }

    unsafe extern "C" fn start<T: Plugin>(d: PluginData) -> AspResult {
        let i = inst::<T>(d);
        let host = i.host;
        match guard(host, "start", || T::start(host)) {
            Some(Ok(p)) => {
                i.plugin = Some(p);
                ASP_OK
            }
            Some(Err(e)) => {
                host.error(&e);
                ASP_ERR_UNAVAILABLE
            }
            None => ASP_ERR_UNAVAILABLE,
        }
    }
    unsafe extern "C" fn stop<T: Plugin>(d: PluginData) {
        let i = inst::<T>(d);
        if let Some(mut p) = i.plugin.take() {
            // Dropped inside the guard too: a panic in its Drop must not unwind into the host.
            guard(i.host, "stop", move || {
                p.stop();
                drop(p);
            });
        }
    }
    unsafe extern "C" fn frame<T: Plugin>(d: PluginData, dt: f64) {
        let i = inst::<T>(d);
        if let Some(p) = i.plugin.as_mut() {
            guard(i.host, "frame", || p.frame(dt));
        }
    }
    unsafe extern "C" fn action<T: Plugin>(d: PluginData, a: AspAction, pressed: i32) {
        let i = inst::<T>(d);
        if let Some(p) = i.plugin.as_mut() {
            guard(i.host, "action", || p.action(Action(a), pressed != 0));
        }
    }
    unsafe extern "C" fn pointer<T: Plugin>(d: PluginData, o: AspOverlay, e: *const AspPointerEvent) {
        let i = inst::<T>(d);
        let (Some(p), Some(e)) = (i.plugin.as_mut(), e.as_ref().and_then(PointerEvent::from_ld)) else { return };
        guard(i.host, "pointer", || p.pointer(Screen(o), &e));
    }
    unsafe extern "C" fn panel_pointer<T: Plugin>(d: PluginData, panel: u32, e: *const AspPointerEvent) {
        let i = inst::<T>(d);
        let (Some(p), Some(e)) = (i.plugin.as_mut(), e.as_ref().and_then(PointerEvent::from_ld)) else { return };
        guard(i.host, "panel_pointer", || p.panel_pointer(panel, &e));
    }

    unsafe extern "C" fn filter<T: Plugin>(d: PluginData, panel: u32, src: *mut c_void, dst: *mut c_void) {
        let i = inst::<T>(d);
        if let Some(p) = i.plugin.as_mut() {
            guard(i.host, "filter", || p.filter(panel, src, dst));
        }
    }

    unsafe extern "C" fn hosted_changed<T: Plugin>(d: PluginData, id: AspStr, what: i32) {
        let i = inst::<T>(d);
        let id = id.to_string();
        if let Some(p) = i.plugin.as_mut() {
            guard(i.host, "hosted_changed", || p.hosted_changed(&id, what));
        }
    }

    /// What `export_plugin!` calls.
    ///
    /// # Safety
    /// `host` must be the host's table, as given to `asprena_plugin_entry`.
    pub unsafe fn entry<T: Plugin>(host: *const AspHost, abi_version: u32) -> *const AspPlugin {
        if host.is_null() || !(ASP_ABI_VERSION_MIN..=ASP_ABI_VERSION).contains(&abi_version) || ((*host).size as usize) < std::mem::size_of::<AspHost>() {
            return std::ptr::null();
        }
        // Lives until the DLL is unloaded (one per load; a few bytes).
        let inst = Box::into_raw(Box::new(Instance::<T> { host: Host { raw: host }, plugin: None }));
        if cfg!(panic = "abort") {
            // The guards above cannot catch anything: a panic closes Asprena.
            (*inst).host.warn("built with panic = \"abort\": a panic in this plugin closes Asprena (build with panic = \"unwind\")");
        }
        let table = Box::new(AspPlugin {
            size: std::mem::size_of::<AspPlugin>() as u32,
            plugin_data: inst as *mut c_void,
            start: Some(start::<T>),
            stop: Some(stop::<T>),
            frame: Some(frame::<T>),
            action: Some(action::<T>),
            pointer: Some(pointer::<T>),
            layout: None,
            filter: Some(filter::<T>),
            panel_pointer: Some(panel_pointer::<T>),
            hosted_changed: Some(hosted_changed::<T>),
        });
        Box::into_raw(table)
    }
}

/// Exports `asprena_plugin_entry` for a type implementing [`Plugin`].
#[macro_export]
macro_rules! export_plugin {
    ($t:ty) => {
        #[no_mangle]
        pub unsafe extern "C" fn asprena_plugin_entry(
            host: *const $crate::abi::AspHost,
            abi_version: u32,
        ) -> *const $crate::abi::AspPlugin {
            $crate::__rt::entry::<$t>(host, abi_version)
        }
    };
}
