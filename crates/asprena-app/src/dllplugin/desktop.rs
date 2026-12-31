//! Desktop panels a plugin opens and closes. The host functions record requests; the
//! app (app.rs) turns them into panels like the user's own, marked temporary (not saved).
//! Panel ids given to plugins are numbers from FIRST_PANEL; the app's panels are named by
//! strings ("ldp-<n>"), so both are kept here.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use asprena_core::config::CaptureSource;
use asprena_core::math::Pose;

use super::abi::*;
use super::{ctx, pose_from_ld, HostData};

/// First panel id handed to plugins (as in next).
pub const FIRST_PANEL: u32 = 1_000_000;

/// What a plugin asked for, for the app to do.
#[derive(Clone, Debug)]
pub enum PanelRequest {
    /// `owner` is the plugin that opened it: a name already in use is
    /// only the same plugin re-opening when the owner matches.
    Open { name: String, owner: String, source: CaptureSource, pose: Pose, width_m: f32 },
    Close { name: String },
    /// Fractions cut off: left, top, right, bottom.
    Crop { name: String, crop: [f32; 4] },
    Lock { name: String, locked: bool },
}

#[derive(Default)]
pub(super) struct Desktop {
    next: Cell<u32>,
    /// id -> (owner plugin, the app's panel name)
    panels: RefCell<BTreeMap<u32, (String, String)>>,
    requests: RefCell<Vec<PanelRequest>>,
    toggle: Cell<bool>,
    /// Numbers for the user's own panels (filter() names panels by number).
    user_ids: RefCell<BTreeMap<String, u32>>,
    /// Panels whose ray goes to the plugin (desktop_open_window_input), not the desktop.
    input: RefCell<std::collections::BTreeSet<u32>>,
}

impl Desktop {
    /// The app's name for a plugin panel id.
    pub fn name_of(id: u32) -> String {
        format!("ldp-{id}")
    }
}

impl super::Plugins {
    /// Panels to open and close (taken once).
    pub fn take_panel_requests(&self) -> Vec<PanelRequest> {
        std::mem::take(&mut *self.shared.desktop.requests.borrow_mut())
    }

    /// A plugin asked to hide or show the panels (desktop_toggle_panels) since the last call.
    pub fn take_toggle_request(&self) -> bool {
        self.shared.desktop.toggle.take()
    }

    /// The user (or the app) removed this panel: the plugin's id for it is gone.
    pub fn panel_gone(&self, name: &str) {
        if let Some(id) = name.strip_prefix("ldp-").and_then(|n| n.parse::<u32>().ok()) {
            self.shared.desktop.input.borrow_mut().remove(&id);
        }
        self.shared.desktop.panels.borrow_mut().retain(|_, p| p.1 != name);
    }

    /// The app refused this plugin's panel (name in use, panel limit):
    /// its id is gone, but another plugin's panel of the same name -- and
    /// the user's panel that owns the name -- are untouched.
    pub fn panel_rejected(&self, name: &str, owner: &str) {
        let d = &self.shared.desktop;
        let mut panels = d.panels.borrow_mut();
        let gone: Vec<u32> =
            panels.iter().filter(|(_, p)| p.0 == owner && p.1 == name).map(|(id, _)| *id).collect();
        for id in gone {
            d.input.borrow_mut().remove(&id);
            panels.remove(&id);
        }
    }

    /// The number plugins know panel `name` by: a plugin's panel keeps its own, the user's
    /// panels get 1, 2, ... in the order they are first asked for.
    pub fn panel_id(&self, name: &str) -> u32 {
        if let Some(id) = name.strip_prefix("ldp-").and_then(|n| n.parse().ok()) {
            return id;
        }
        let mut ids = self.shared.desktop.user_ids.borrow_mut();
        let n = ids.len() as u32 + 1;
        *ids.entry(name.to_string()).or_insert(n)
    }

    /// The plugin's number for panel `name` when its ray goes to the plugin.
    pub fn input_panel(&self, name: &str) -> Option<u32> {
        let id: u32 = name.strip_prefix("ldp-")?.parse().ok()?;
        self.shared.desktop.input.borrow().contains(&id).then_some(id)
    }

    /// The ray on an input panel: to the plugin that opened it.
    pub fn panel_pointer(&self, id: u32, ev: &AspPointerEvent) {
        let Some(owner) = self.shared.desktop.panels.borrow().get(&id).map(|p| p.0.clone()) else { return };
        if let Some(p) = self.loaded.iter().find(|p| p.manifest.id == owner) {
            if let Some(f) = p.table.panel_pointer {
                self.call(p, "panel_pointer", || unsafe { f(p.table.plugin_data, id, ev) });
            }
        }
    }

    /// The panels plugins have open: (plugin id, panel id, app name).
    pub fn plugin_panels(&self) -> Vec<(String, u32, String)> {
        self.shared.desktop.panels.borrow().iter().map(|(id, p)| (p.0.clone(), *id, p.1.clone())).collect()
    }

    /// A plugin stopped: its panels close.
    pub(super) fn close_panels_of(&self, plugin: &str) {
        let d = &self.shared.desktop;
        let mut panels = d.panels.borrow_mut();
        let gone: Vec<u32> = panels.iter().filter(|(_, p)| p.0 == plugin).map(|(id, _)| *id).collect();
        for id in gone {
            d.input.borrow_mut().remove(&id);
            if let Some((_, name)) = panels.remove(&id) {
                d.requests.borrow_mut().push(PanelRequest::Close { name });
            }
        }
    }
}

/// Where a placement puts a panel now (desktop panels are placed once; the user moves them).
fn resolve(c: &super::Ctx, p: &AspPlacement) -> Result<(Pose, f32), AspResult> {
    if !(p.width_m > 0.0 && p.width_m < 100.0) {
        return Err(ASP_ERR_INVALID);
    }
    let offset = pose_from_ld(&p.offset).ok_or(ASP_ERR_INVALID)?;
    let base = match p.anchor {
        ASP_ANCHOR_SPACE => Some(Pose::new(glam::Vec3::ZERO, glam::Quat::IDENTITY)),
        a @ (ASP_ANCHOR_HEAD | ASP_ANCHOR_LEFT_HAND | ASP_ANCHOR_RIGHT_HAND) => c.shared.poses.get()[(a - 1) as usize],
        _ => return Err(ASP_ERR_INVALID),
    };
    let base = base.ok_or(ASP_ERR_UNAVAILABLE)?;
    Ok((base.composed(&offset), p.width_m))
}

unsafe fn open(h: HostData, source: CaptureSource, p: *const AspPlacement, out: *mut u32, input: bool) -> AspResult {
    if p.is_null() || out.is_null() {
        return ASP_ERR_INVALID;
    }
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    let (pose, width_m) = match resolve(c, &*p) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let d = &c.shared.desktop;
    // A cap per plugin, and ids never wrap into the user's panel numbers or
    // another panel's.
    if d.panels.borrow().values().filter(|p| p.0 == c.manifest.id).count() >= 256 {
        return ASP_ERR_BUSY;
    }
    let Some(id) = FIRST_PANEL.checked_add(d.next.get()).filter(|id| *id < u32::MAX) else {
        return ASP_ERR_UNAVAILABLE;
    };
    d.next.set(d.next.get().wrapping_add(1));
    let name = Desktop::name_of(id);
    d.panels.borrow_mut().insert(id, (c.manifest.id.clone(), name.clone()));
    if input {
        d.input.borrow_mut().insert(id);
    }
    let owner = c.manifest.id.clone();
    d.requests.borrow_mut().push(PanelRequest::Open { name, owner, source, pose, width_m });
    *out = id;
    ASP_OK
}

/// A window the user could show (as the taskbar lists them): hwnd, title, program.
fn windows() -> Vec<(u64, String, String)> {
    crate::capture::enumerate_sources(false, false)
        .into_iter()
        .filter(|s| s.hwnd != 0)
        .map(|s| (s.hwnd, s.title, s.process))
        .collect()
}

pub(super) unsafe extern "C" fn host_desktop_toggle_panels(h: HostData) -> AspResult {
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    c.shared.desktop.toggle.set(true);
    ASP_OK
}

pub(super) unsafe extern "C" fn host_desktop_open_panel(h: HostData, monitor: u32, p: *const AspPlacement, out: *mut u32) -> AspResult {
    if ctx(h).is_none() {
        return ASP_ERR_INVALID;
    }
    let Some(device) = crate::capture::monitor_devices().into_iter().nth(monitor as usize) else {
        return ASP_ERR_NOT_FOUND;
    };
    open(h, CaptureSource::Monitor { index: monitor, device }, p, out, false)
}

pub(super) unsafe extern "C" fn host_desktop_open_window(h: HostData, window: u64, p: *const AspPlacement, out: *mut u32) -> AspResult {
    if ctx(h).is_none() {
        return ASP_ERR_INVALID;
    }
    let Some((hwnd, title, process)) = windows().into_iter().find(|w| w.0 == window) else { return ASP_ERR_NOT_FOUND };
    open(h, CaptureSource::Window { hwnd, title, process }, p, out, false)
}

/// Like desktop_open_window, but the ray on the panel goes to the plugin's panel_pointer
/// (for a window the plugin draws itself) and does not move the desktop cursor.
pub(super) unsafe extern "C" fn host_desktop_open_window_input(h: HostData, window: u64, p: *const AspPlacement, out: *mut u32) -> AspResult {
    if ctx(h).is_none() {
        return ASP_ERR_INVALID;
    }
    // Also a window of this process: one the plugin made for the panel (not in the taskbar).
    let own = || crate::capture::own_window_title(window).map(|t| (window, t, "Asprena".to_string()));
    let Some((hwnd, title, process)) = windows().into_iter().find(|w| w.0 == window).or_else(own) else { return ASP_ERR_NOT_FOUND };
    open(h, CaptureSource::Window { hwnd, title, process }, p, out, true)
}

pub(super) unsafe extern "C" fn host_desktop_close_panel(h: HostData, id: u32) -> AspResult {
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    let d = &c.shared.desktop;
    let mut panels = d.panels.borrow_mut();
    match panels.get(&id) {
        Some((owner, _)) if *owner == c.manifest.id => {
            let (_, name) = panels.remove(&id).unwrap();
            d.input.borrow_mut().remove(&id);
            d.requests.borrow_mut().push(PanelRequest::Close { name });
            ASP_OK
        }
        _ => ASP_ERR_NOT_FOUND,
    }
}

/// The app's name of panel `id`, if this plugin opened it.
unsafe fn own_panel(h: HostData, id: u32) -> Option<String> {
    let Some(c) = ctx(h) else { return None };
    c.shared.desktop.panels.borrow().get(&id).filter(|p| p.0 == c.manifest.id).map(|p| p.1.clone())
}

/// Each side below 1, and something left both ways (as in next).
pub fn crop_ok(c: [f32; 4]) -> bool {
    c.iter().all(|v| (0.0..1.0).contains(v)) && c[0] + c[2] < 0.95 && c[1] + c[3] < 0.95
}

pub(super) unsafe extern "C" fn host_desktop_crop_panel(h: HostData, id: u32, l: f32, t: f32, r: f32, b: f32) -> AspResult {
    let Some(name) = own_panel(h, id) else { return ASP_ERR_NOT_FOUND };
    let crop = [l, t, r, b];
    if !crop_ok(crop) {
        return ASP_ERR_INVALID;
    }
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    c.shared.desktop.requests.borrow_mut().push(PanelRequest::Crop { name, crop });
    ASP_OK
}

pub(super) unsafe extern "C" fn host_desktop_lock_panel(h: HostData, id: u32, locked: i32) -> AspResult {
    let Some(name) = own_panel(h, id) else { return ASP_ERR_NOT_FOUND };
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    c.shared.desktop.requests.borrow_mut().push(PanelRequest::Lock { name, locked: locked != 0 });
    ASP_OK
}

pub(super) unsafe extern "C" fn host_desktop_list_windows(h: HostData, out: *mut u64, count: *mut usize) -> AspResult {
    if ctx(h).is_none() {
        return ASP_ERR_INVALID;
    }
    if count.is_null() {
        return ASP_ERR_INVALID;
    }
    let list: Vec<u64> = windows().into_iter().map(|w| w.0).collect();
    let room = *count;
    *count = list.len();
    if out.is_null() || room < list.len() {
        return ASP_ERR_TOO_SMALL;
    }
    std::ptr::copy_nonoverlapping(list.as_ptr(), out, list.len());
    ASP_OK
}

pub(super) unsafe extern "C" fn host_desktop_window_title(h: HostData, window: u64, out: *mut u8, len: *mut usize) -> AspResult {
    if ctx(h).is_none() {
        return ASP_ERR_INVALID;
    }
    if len.is_null() {
        return ASP_ERR_INVALID;
    }
    let Some((_, t, _)) = windows().into_iter().find(|w| w.0 == window) else { return ASP_ERR_NOT_FOUND };
    let need = t.len();
    if out.is_null() || *len < need {
        *len = need;
        return ASP_ERR_TOO_SMALL;
    }
    std::ptr::copy_nonoverlapping(t.as_ptr(), out, need);
    *len = need;
    ASP_OK
}

pub(super) unsafe extern "C" fn host_desktop_list_monitors(h: HostData, out: *mut AspMonitor, count: *mut usize) -> AspResult {
    if ctx(h).is_none() {
        return ASP_ERR_INVALID;
    }
    if count.is_null() {
        return ASP_ERR_INVALID;
    }
    let list = crate::capture::monitor_rects();
    let room = *count;
    *count = list.len();
    if out.is_null() || room < list.len() {
        return ASP_ERR_TOO_SMALL;
    }
    for (i, (x, y, width, height, primary)) in list.into_iter().enumerate() {
        *out.add(i) = AspMonitor { index: i as u32, x, y, width, height, primary: primary as i32 };
    }
    ASP_OK
}

#[cfg(test)]
mod tests {
    use super::super::tests::{test_ctx, test_h};
    use super::super::{Plugins, pose_to_ld};
    use super::*;

    fn placement(anchor: AspAnchor, x: f32, width_m: f32) -> AspPlacement {
        let pose = Pose::new(glam::Vec3::new(x, 1.0, -1.0), glam::Quat::IDENTITY);
        AspPlacement { anchor, anchor_overlay: 0, offset: pose_to_ld(&pose), width_m }
    }

    #[test]
    fn open_close_and_ids() {
        let ps = Plugins::new(None);
        let c = test_ctx(&ps);
        let h = test_h(&c);
        let mut id = 0u32;
        unsafe {
            // Monitor 0 exists on any desktop the tests run on.
            assert_eq!(host_desktop_open_panel(h, 0, &placement(ASP_ANCHOR_SPACE, 0.5, 1.2), &mut id), ASP_OK);
            assert_eq!(id, FIRST_PANEL);
            assert_eq!(host_desktop_open_panel(h, 999, &placement(ASP_ANCHOR_SPACE, 0.0, 1.0), &mut id), ASP_ERR_NOT_FOUND);
            assert_eq!(host_desktop_open_panel(h, 0, &placement(ASP_ANCHOR_SPACE, 0.0, 0.0), &mut id), ASP_ERR_INVALID);
            // No head pose yet.
            assert_eq!(host_desktop_open_panel(h, 0, &placement(ASP_ANCHOR_HEAD, 0.0, 1.0), &mut id), ASP_ERR_UNAVAILABLE);
            assert_eq!(host_desktop_open_window(h, 1, &placement(ASP_ANCHOR_SPACE, 0.0, 1.0), &mut id), ASP_ERR_NOT_FOUND);
            let reqs = ps.take_panel_requests();
            assert_eq!(reqs.len(), 1);
            let PanelRequest::Open { name, owner, source, pose, width_m } = &reqs[0] else { panic!() };
            assert_eq!((name.as_str(), owner.as_str(), width_m), ("ldp-1000000", "t", &1.2));
            assert!(matches!(source, CaptureSource::Monitor { index: 0, .. }));
            assert_eq!(pose.position.x, 0.5);
            assert_eq!(ps.plugin_panels(), [("t".to_string(), FIRST_PANEL, "ldp-1000000".to_string())]);
            // Closed by the plugin: a request; again: not found.
            assert_eq!(host_desktop_close_panel(h, FIRST_PANEL), ASP_OK);
            assert!(matches!(&ps.take_panel_requests()[..], [PanelRequest::Close { name }] if name == "ldp-1000000"));
            assert_eq!(host_desktop_close_panel(h, FIRST_PANEL), ASP_ERR_NOT_FOUND);
            // Closed by the user: the id is gone.
            host_desktop_open_panel(h, 0, &placement(ASP_ANCHOR_SPACE, 0.0, 1.0), &mut id);
            ps.panel_gone(&Desktop::name_of(id));
            assert!(ps.plugin_panels().is_empty());
            // Monitors and windows.
            let mut n = 0usize;
            assert_eq!(host_desktop_list_monitors(h, std::ptr::null_mut(), &mut n), ASP_ERR_TOO_SMALL);
            assert!(n >= 1);
            let mut mons = vec![AspMonitor::default(); n];
            assert_eq!(host_desktop_list_monitors(h, mons.as_mut_ptr(), &mut n), ASP_OK);
            assert!(mons.iter().filter(|m| m.primary == 1).count() == 1 && mons[0].width > 0);
            let mut n = 0usize;
            host_desktop_list_windows(h, std::ptr::null_mut(), &mut n);
            let mut wins = vec![0u64; n + 8];
            let mut room = wins.len();
            assert_eq!(host_desktop_list_windows(h, wins.as_mut_ptr(), &mut room), ASP_OK);
            assert_eq!(host_desktop_open_window_input(h, 1, &placement(ASP_ANCHOR_SPACE, 0.0, 1.0), &mut id), ASP_ERR_NOT_FOUND);
            if let Some(&w) = wins[..room].first() {
                // Its ray goes to the plugin; a normal panel's does not.
                if host_desktop_open_window_input(h, w, &placement(ASP_ANCHOR_SPACE, 0.0, 1.0), &mut id) == ASP_OK {
                    assert_eq!(ps.input_panel(&Desktop::name_of(id)), Some(id));
                    host_desktop_close_panel(h, id);
                    assert_eq!(ps.input_panel(&Desktop::name_of(id)), None);
                }
                let mut plain = 0u32;
                host_desktop_open_window(h, w, &placement(ASP_ANCHOR_SPACE, 0.0, 1.0), &mut plain);
                assert_eq!(ps.input_panel(&Desktop::name_of(plain)), None);
                ps.take_panel_requests();
            }
            if let Some(&w) = wins[..room].first() {
                let mut len = 0usize;
                let r = host_desktop_window_title(h, w, std::ptr::null_mut(), &mut len);
                assert!(r == ASP_ERR_TOO_SMALL || r == ASP_ERR_NOT_FOUND);
            }
            assert_eq!((ps.panel_id("ldp-1000003"), ps.panel_id("panel-a"), ps.panel_id("panel-b"), ps.panel_id("panel-a")), (1000003, 1, 2, 1));
            // Crop and lock: only its own panels, and something must be left.
            host_desktop_open_panel(h, 0, &placement(ASP_ANCHOR_SPACE, 0.0, 1.0), &mut id);
            ps.take_panel_requests();
            assert_eq!(host_desktop_crop_panel(h, id, 0.1, 0.0, 0.2, 0.5), ASP_OK);
            assert_eq!(host_desktop_crop_panel(h, id, 0.5, 0.0, 0.5, 0.0), ASP_ERR_INVALID);
            assert_eq!(host_desktop_crop_panel(h, id, -0.1, 0.0, 0.0, 0.0), ASP_ERR_INVALID);
            assert_eq!(host_desktop_crop_panel(h, 7, 0.0, 0.0, 0.0, 0.0), ASP_ERR_NOT_FOUND);
            assert_eq!(host_desktop_lock_panel(h, id, 1), ASP_OK);
            assert_eq!(host_desktop_lock_panel(h, 7, 1), ASP_ERR_NOT_FOUND);
            let reqs = ps.take_panel_requests();
            assert!(matches!(&reqs[..], [PanelRequest::Crop { crop, .. }, PanelRequest::Lock { locked: true, .. }] if *crop == [0.1, 0.0, 0.2, 0.5]));
            assert_eq!(host_desktop_toggle_panels(h), ASP_OK);
            assert!(ps.take_toggle_request() && !ps.take_toggle_request());
        }
    }
}
