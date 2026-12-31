//! Rust mirror of docs/asprena_plugin.h (ABI version 2).
//! Keep the field order identical to the header. C enums are 32-bit ints on Windows.
#![allow(dead_code)]

use std::ffi::c_void;

/// 2 added `notify`, `sound_play` and the hosted plugins (`hosted_*`) at the end of
/// [`AspHost`] (and [`AspNotification`]), and `hosted_changed` at the end of [`AspPlugin`].
pub const ASP_ABI_VERSION: u32 = 2;
/// The oldest version a host still loads: a plugin built for it gets the same table (its
/// `size` tells what is there).
pub const ASP_ABI_VERSION_MIN: u32 = 1;
pub const ENTRY_NAME: &[u8] = b"asprena_plugin_entry\0";

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AspStr {
    pub ptr: *const u8,
    pub len: usize,
}

impl AspStr {
    /// The longest string read: a longer `len` (a wrong length, or `SIZE_MAX` meant as
    /// "up to the NUL", which this ABI does not take) reads as "".
    pub const MAX_LEN: usize = 16 << 20;

    /// Reads a plugin string; invalid UTF-8 becomes U+FFFD, NULL becomes "".
    ///
    /// # Safety
    /// `ptr` must point to `len` readable bytes (or be NULL).
    pub unsafe fn to_string(self) -> String {
        if self.ptr.is_null() || self.len == 0 || self.len > Self::MAX_LEN {
            return String::new();
        }
        String::from_utf8_lossy(std::slice::from_raw_parts(self.ptr, self.len)).into_owned()
    }
}

pub type AspResult = i32;
pub const ASP_OK: AspResult = 0;
pub const ASP_ERR_INVALID: AspResult = 1;
pub const ASP_ERR_NOT_FOUND: AspResult = 2;
pub const ASP_ERR_DENIED: AspResult = 3;
pub const ASP_ERR_UNAVAILABLE: AspResult = 4;
pub const ASP_ERR_TOO_SMALL: AspResult = 5;
pub const ASP_ERR_BUSY: AspResult = 6;

pub type AspLogLevel = i32;
pub type AspAnchor = i32;
pub type AspPointerKind = i32;
pub type AspHand = i32;
pub type AspOverlay = u64;
pub type AspAction = u32;

pub const ASP_ANCHOR_SPACE: AspAnchor = 0;
pub const ASP_ANCHOR_HEAD: AspAnchor = 1;
pub const ASP_ANCHOR_LEFT_HAND: AspAnchor = 2;
pub const ASP_ANCHOR_RIGHT_HAND: AspAnchor = 3;
pub const ASP_ANCHOR_OVERLAY: AspAnchor = 4;

pub const ASP_POINTER_ENTER: AspPointerKind = 0;
pub const ASP_POINTER_MOVE: AspPointerKind = 1;
pub const ASP_POINTER_LEAVE: AspPointerKind = 2;
pub const ASP_POINTER_DOWN: AspPointerKind = 3;
pub const ASP_POINTER_UP: AspPointerKind = 4;
pub const ASP_POINTER_SCROLL: AspPointerKind = 5;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct AspVec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct AspQuat {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct AspPose {
    pub position: AspVec3,
    pub rotation: AspQuat,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct AspPlacement {
    pub anchor: AspAnchor,
    pub anchor_overlay: AspOverlay,
    pub offset: AspPose,
    pub width_m: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct AspPointerEvent {
    pub kind: AspPointerKind,
    pub hand: AspHand,
    pub u: f32,
    pub v: f32,
    pub button: u32,
    pub scroll_x: f32,
    pub scroll_y: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AspLayoutRequest {
    pub overlay: AspOverlay,
    pub placement: AspPlacement,
    pub resolved: AspPose,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AspMonitor {
    pub index: u32,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub primary: i32,
}

pub type HostData = *mut c_void;

#[repr(C)]
pub struct AspHost {
    pub size: u32,
    pub abi_version: u32,
    pub host_data: HostData,

    pub log: unsafe extern "C" fn(HostData, AspLogLevel, AspStr),
    pub post: unsafe extern "C" fn(HostData, Option<unsafe extern "C" fn(*mut c_void)>, *mut c_void) -> AspResult,
    pub time_seconds: unsafe extern "C" fn(HostData) -> f64,

    pub setting_get: unsafe extern "C" fn(HostData, AspStr, *mut u8, *mut usize) -> AspResult,
    pub setting_set: unsafe extern "C" fn(HostData, AspStr, AspStr) -> AspResult,

    pub action_register: unsafe extern "C" fn(HostData, AspStr, AspStr, AspStr) -> AspAction,

    pub overlay_create: unsafe extern "C" fn(HostData, AspStr, AspStr) -> AspOverlay,
    pub overlay_destroy: unsafe extern "C" fn(HostData, AspOverlay),
    pub overlay_set_pixels: unsafe extern "C" fn(HostData, AspOverlay, *const u8, u32, u32, u32) -> AspResult,
    pub overlay_get_d3d11_device: unsafe extern "C" fn(HostData) -> *mut c_void,
    pub overlay_set_d3d11_texture: unsafe extern "C" fn(HostData, AspOverlay, *mut c_void) -> AspResult,
    pub overlay_show: unsafe extern "C" fn(HostData, AspOverlay, i32) -> AspResult,
    pub overlay_request_placement: unsafe extern "C" fn(HostData, AspOverlay, *const AspPlacement) -> AspResult,

    pub desktop_open_panel: unsafe extern "C" fn(HostData, u32, *const AspPlacement, *mut u32) -> AspResult,
    pub desktop_close_panel: unsafe extern "C" fn(HostData, u32) -> AspResult,

    pub input_send_text: unsafe extern "C" fn(HostData, AspStr) -> AspResult,
    pub input_send_key: unsafe extern "C" fn(HostData, u32, i32) -> AspResult,

    pub vr_get_pose: unsafe extern "C" fn(HostData, AspAnchor, *mut AspPose) -> AspResult,
    pub vr_get_battery: unsafe extern "C" fn(HostData, AspHand, *mut f32) -> AspResult,
    pub desktop_list_monitors: unsafe extern "C" fn(HostData, *mut AspMonitor, *mut usize) -> AspResult,
    pub input_send_scan: unsafe extern "C" fn(HostData, u32, i32, i32) -> AspResult,
    pub desktop_set_filter: unsafe extern "C" fn(HostData, i32) -> AspResult,
    pub settings_open: unsafe extern "C" fn(HostData) -> AspResult,
    pub desktop_list_windows: unsafe extern "C" fn(HostData, *mut u64, *mut usize) -> AspResult,
    pub desktop_window_title: unsafe extern "C" fn(HostData, u64, *mut u8, *mut usize) -> AspResult,
    pub desktop_open_window: unsafe extern "C" fn(HostData, u64, *const AspPlacement, *mut u32) -> AspResult,
    pub desktop_crop_panel: unsafe extern "C" fn(HostData, u32, f32, f32, f32, f32) -> AspResult,
    pub desktop_lock_panel: unsafe extern "C" fn(HostData, u32, i32) -> AspResult,
    pub desktop_open_window_input: unsafe extern "C" fn(HostData, u64, *const AspPlacement, *mut u32) -> AspResult,
    pub overlay_set_grabbable: unsafe extern "C" fn(HostData, AspOverlay, i32) -> AspResult,
    pub overlay_get_placement: unsafe extern "C" fn(HostData, AspOverlay, *mut AspPlacement) -> AspResult,
    pub desktop_toggle_panels: unsafe extern "C" fn(HostData) -> AspResult,
    // ABI 2
    pub notify: unsafe extern "C" fn(HostData, *const AspNotification) -> AspResult,
    pub sound_play: unsafe extern "C" fn(HostData, AspStr, f32) -> AspResult,
    pub hosted_set: unsafe extern "C" fn(HostData, AspStr) -> AspResult,
    pub hosted_state: unsafe extern "C" fn(HostData, AspStr, i32, AspStr) -> AspResult,
    pub hosted_log: unsafe extern "C" fn(HostData, AspStr, AspLogLevel, AspStr) -> AspResult,
    pub keyboard_show: unsafe extern "C" fn(HostData, i32) -> AspResult,
}

pub const ASP_NOTIFY_INFO: i32 = 0;
pub const ASP_NOTIFY_SUCCESS: i32 = 1;
pub const ASP_NOTIFY_WARNING: i32 = 2;
pub const ASP_NOTIFY_ERROR: i32 = 3;

/// [`AspPlugin::hosted_changed`]: turned on or off, or a setting changed.
pub const ASP_HOSTED_SETTINGS: i32 = 0;
/// [`AspPlugin::hosted_changed`]: the restart button.
pub const ASP_HOSTED_RESTART: i32 = 1;
/// [`AspPlugin::hosted_changed`]: the approve button, shown while the hosted plugin's
/// manifest has `approval = "unapproved"` or `"changed"`. The hosting plugin asks for the
/// approval itself (Asprena keeps no record of it) and sends the manifest again.
pub const ASP_HOSTED_APPROVE: i32 = 2;

/// A notification shown by Asprena (toast and the wrist menu's list), as its own are.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AspNotification {
    /// sizeof(AspNotification) of the plugin.
    pub size: u32,
    /// ASP_NOTIFY_*
    pub kind: i32,
    pub title: AspStr,
    pub body: AspStr,
    /// Who it is from; empty: the plugin's name.
    pub app_name: AspStr,
    /// An image file (relative to the plugin's folder, or absolute); empty: the plugin's icon.png.
    pub icon_file: AspStr,
    /// A sound file played instead of the usual notification sound; empty: the usual one.
    pub sound_file: AspStr,
    /// Seconds on screen; 0: the user's setting.
    pub duration_s: f32,
    /// 0..1, for sound_file.
    pub sound_volume: f32,
    /// 0xRRGGBB for the toast's stripe; -1: the theme's.
    pub accent: i32,
}

pub type PluginData = *mut c_void;

#[repr(C)]
pub struct AspPlugin {
    pub size: u32,
    pub plugin_data: PluginData,
    pub start: Option<unsafe extern "C" fn(PluginData) -> AspResult>,
    pub stop: Option<unsafe extern "C" fn(PluginData)>,
    pub frame: Option<unsafe extern "C" fn(PluginData, f64)>,
    pub action: Option<unsafe extern "C" fn(PluginData, AspAction, i32)>,
    pub pointer: Option<unsafe extern "C" fn(PluginData, AspOverlay, *const AspPointerEvent)>,
    pub layout: Option<unsafe extern "C" fn(PluginData, *const AspLayoutRequest, usize, *mut AspPose)>,
    pub filter: Option<unsafe extern "C" fn(PluginData, u32, *mut c_void, *mut c_void)>,
    pub panel_pointer: Option<unsafe extern "C" fn(PluginData, u32, *const AspPointerEvent)>,
    pub hosted_changed: Option<unsafe extern "C" fn(PluginData, AspStr, i32)>,
}

pub type AspPluginEntry = unsafe extern "C" fn(*const AspHost, u32) -> *const AspPlugin;

/// Copy of a plugin's table, keeping only entries that its `size` covers, so a plugin
/// built against an older (shorter) table never has bytes past its end read.
pub struct PluginTable {
    pub plugin_data: PluginData,
    pub start: Option<unsafe extern "C" fn(PluginData) -> AspResult>,
    pub stop: Option<unsafe extern "C" fn(PluginData)>,
    pub frame: Option<unsafe extern "C" fn(PluginData, f64)>,
    pub action: Option<unsafe extern "C" fn(PluginData, AspAction, i32)>,
    pub pointer: Option<unsafe extern "C" fn(PluginData, AspOverlay, *const AspPointerEvent)>,
    pub layout: Option<unsafe extern "C" fn(PluginData, *const AspLayoutRequest, usize, *mut AspPose)>,
    pub filter: Option<unsafe extern "C" fn(PluginData, u32, *mut c_void, *mut c_void)>,
    pub panel_pointer: Option<unsafe extern "C" fn(PluginData, u32, *const AspPointerEvent)>,
    pub hosted_changed: Option<unsafe extern "C" fn(PluginData, AspStr, i32)>,
}

impl PluginTable {
    /// # Safety
    /// `p` must point to a table at least `size` bytes long (and at least 4 bytes).
    pub unsafe fn read(p: *const AspPlugin) -> Option<PluginTable> {
        let size = std::ptr::read_unaligned(p as *const u32) as usize;
        // The size of a field, without making a reference to it (it may lie past the end
        // of an older, shorter table).
        fn pointee_size<T>(_: *const T) -> usize {
            std::mem::size_of::<T>()
        }
        macro_rules! field {
            ($f:ident) => {{
                let end = std::mem::offset_of!(AspPlugin, $f) + pointee_size(std::ptr::addr_of!((*p).$f));
                if end <= size {
                    (*p).$f
                } else {
                    None
                }
            }};
        }
        if size < std::mem::offset_of!(AspPlugin, start) {
            return None;
        }
        Some(PluginTable {
            plugin_data: (*p).plugin_data,
            start: field!(start),
            stop: field!(stop),
            frame: field!(frame),
            action: field!(action),
            pointer: field!(pointer),
            layout: field!(layout),
            filter: field!(filter),
            panel_pointer: field!(panel_pointer),
            hosted_changed: field!(hosted_changed),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// Offsets must match the C header on x64. The numbers were printed by a C program
    /// compiled with cl against docs/asprena_plugin.h (2026-12-07).
    #[test]
    fn layout_matches_header_x64() {
        assert_eq!(size_of::<AspStr>(), 16);
        assert_eq!(size_of::<AspPose>(), 28);
        assert_eq!(size_of::<AspPlacement>(), 48);
        assert_eq!(offset_of!(AspPlacement, offset), 16);
        assert_eq!(size_of::<AspPointerEvent>(), 28);
        assert_eq!(offset_of!(AspHost, host_data), 8);
        assert_eq!(offset_of!(AspHost, log), 16);
        assert_eq!(size_of::<AspHost>(), 320, "16 + 38 function pointers");
        assert_eq!(size_of::<AspMonitor>(), 24);
        assert_eq!(offset_of!(AspHost, vr_get_battery), 160);
        assert_eq!(offset_of!(AspHost, desktop_list_monitors), 168);
        assert_eq!(offset_of!(AspHost, input_send_scan), 176);
        assert_eq!(offset_of!(AspHost, desktop_set_filter), 184);
        assert_eq!(offset_of!(AspHost, settings_open), 192);
        assert_eq!(offset_of!(AspHost, desktop_list_windows), 200);
        assert_eq!(offset_of!(AspHost, desktop_window_title), 208);
        assert_eq!(offset_of!(AspHost, desktop_open_window), 216);
        assert_eq!(offset_of!(AspHost, overlay_set_grabbable), 248);
        assert_eq!(offset_of!(AspHost, overlay_get_placement), 256);
        assert_eq!(offset_of!(AspHost, desktop_toggle_panels), 264);
        assert_eq!(offset_of!(AspHost, notify), 272);
        assert_eq!(offset_of!(AspHost, sound_play), 280);
        assert_eq!(offset_of!(AspHost, hosted_set), 288);
        assert_eq!(offset_of!(AspHost, hosted_log), 304);
        assert_eq!(offset_of!(AspHost, keyboard_show), 312);
        assert_eq!(size_of::<AspNotification>(), 104);
        assert_eq!(offset_of!(AspNotification, title), 8);
        assert_eq!(offset_of!(AspNotification, duration_s), 88);
        assert_eq!(offset_of!(AspNotification, accent), 96);
        assert_eq!(offset_of!(AspPlugin, start), 16);
        assert_eq!(size_of::<AspPlugin>(), 88, "16 + 9 function pointers");
    }
}
