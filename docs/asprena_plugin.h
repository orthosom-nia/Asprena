/* SPDX-License-Identifier: MIT
 * Copyright (c) 2026 Asprena contributors
 *
 * Asprena plugin C ABI, version 2.
 * Experimental: until Asprena 1.0 it may change in ways that need a plugin to be
 * rebuilt or changed. The rules below hold within a version of the ABI.
 * See PLUGIN_API.md.
 *
 * Rules:
 *  - Tables start with `size`. New entries are only ever appended; check `size`
 *    (offsetof) before using an entry newer than your plugin.
 *  - Strings are UTF-8 pointer + length and are copied by the host during the call.
 *  - Every callback runs on the host's main thread. Call host functions only from
 *    that thread, except `post` and `time_seconds`; other calls from another thread
 *    are refused (ASP_ERR_INVALID, NULL or 0) and logged once.
 *  - Callbacks must return quickly: the host waits for them, and so does every
 *    VR frame. Calls over 250 ms are written to the plugin's log. Do slow work on a
 *    thread of your own and bring the result back with `post`.
 *  - `stop` must end every thread the plugin started (join them) before it returns:
 *    the DLL is unloaded right after. After `stop`, `post` returns
 *    ASP_ERR_UNAVAILABLE and anything still queued is dropped.
 *  - If `start` fails (returns anything but ASP_OK), `stop` is not called and the
 *    DLL is unloaded.
 *  - Strings the host writes into a plugin's buffer (setting_get, window titles,
 *    ...) are not NUL-terminated: use the length it returns.
 *  - Any AspPlugin function pointer may be NULL.
 *  - Check `host->size` before using an entry newer than your plugin, e.g.
 *    `if (ASP_HOST_HAS(host, notify)) host->notify(...)`.
 *  - The DLL is loaded with a limited search path: DLLs it depends on are found
 *    beside it in the plugin's folder and in System32, not on PATH or in the
 *    current folder.
 *  - Rust plugins must be built with panic = "unwind" (the SDK catches panics at the
 *    boundary; with "abort" a panic closes Asprena).
 */
#ifndef ASPRENA_PLUGIN_H
#define ASPRENA_PLUGIN_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* 2 added notify and sound_play at the end of AspHost (and AspNotification). A host
 * still loads plugins built for 1 (ASP_ABI_VERSION_MIN): their manifest says abi = 1 and
 * their entry gets 1; the table is the same, its size tells what is there. */
#define ASP_ABI_VERSION 2u
#define ASP_ABI_VERSION_MIN 1u

/* Nonzero when the host's table is big enough to hold `field`. */
#define ASP_HOST_HAS(host, field) \
    ((host)->size >= offsetof(AspHost, field) + sizeof((host)->field))

/* At most 16 MiB; longer strings are read as empty. */
typedef struct AspStr {
    const char* ptr;
    size_t len;
} AspStr;

typedef enum AspResult {
    ASP_OK = 0,
    ASP_ERR_INVALID = 1,      /* bad argument */
    ASP_ERR_NOT_FOUND = 2,
    ASP_ERR_DENIED = 3,       /* e.g. input_send not declared in plugin.toml */
    ASP_ERR_UNAVAILABLE = 4,  /* e.g. SteamVR not running */
    ASP_ERR_TOO_SMALL = 5,    /* output buffer too small; *len holds the size needed */
    ASP_ERR_BUSY = 6          /* taken by another plugin (e.g. desktop_set_filter) */
} AspResult;

typedef enum AspLogLevel { ASP_LOG_ERROR = 1, ASP_LOG_WARN, ASP_LOG_INFO, ASP_LOG_DEBUG } AspLogLevel;

typedef struct AspVec3 { float x, y, z; } AspVec3;
typedef struct AspQuat { float x, y, z, w; } AspQuat;
typedef struct AspPose { AspVec3 position; AspQuat rotation; } AspPose;

typedef enum AspAnchor {
    ASP_ANCHOR_SPACE = 0,      /* standing space */
    ASP_ANCHOR_HEAD = 1,
    ASP_ANCHOR_LEFT_HAND = 2,
    ASP_ANCHOR_RIGHT_HAND = 3,
    ASP_ANCHOR_OVERLAY = 4     /* relative to another overlay (anchor_overlay) */
} AspAnchor;

typedef uint64_t AspOverlay;   /* 0 = none */
typedef uint32_t AspAction;    /* 0 = none */

typedef struct AspPlacement {
    AspAnchor anchor;
    AspOverlay anchor_overlay; /* for ASP_ANCHOR_OVERLAY */
    AspPose offset;            /* pose relative to the anchor */
    float width_m;
} AspPlacement;

typedef enum AspPointerKind {
    ASP_POINTER_ENTER = 0, ASP_POINTER_MOVE, ASP_POINTER_LEAVE,
    ASP_POINTER_DOWN, ASP_POINTER_UP, ASP_POINTER_SCROLL
} AspPointerKind;

typedef enum AspHand { ASP_HAND_LEFT = 0, ASP_HAND_RIGHT = 1 } AspHand;

typedef struct AspPointerEvent {
    AspPointerKind kind;
    AspHand hand;
    float u, v;               /* 0..1 from the top-left of the overlay */
    uint32_t button;          /* DOWN/UP: 0 primary, 1 secondary, 2 middle */
    float scroll_x, scroll_y; /* SCROLL: notches */
} AspPointerEvent;

/* One monitor, for desktop_list_monitors. Coordinates are physical desktop pixels. */
typedef struct AspMonitor {
    uint32_t index;           /* pass to desktop_open_panel */
    int32_t x, y;
    uint32_t width, height;
    int32_t primary;          /* 1 for the primary monitor */
} AspMonitor;

typedef struct AspHost AspHost;
struct AspNotification;

/* What the host gives a plugin. */
struct AspHost {
    uint32_t size;            /* sizeof(AspHost) of the host */
    uint32_t abi_version;
    void* host_data;          /* pass back as the first argument */

    /* Basics */
    void (*log)(void* host_data, AspLogLevel level, AspStr message);
    /* Runs fn(user) on the main thread soon. Callable from any thread (with time_seconds).
     * Returns ASP_ERR_UNAVAILABLE once the plugin is stopped; queued calls are then dropped. */
    AspResult (*post)(void* host_data, void (*fn)(void* user), void* user);
    double (*time_seconds)(void* host_data);

    /* Settings: this plugin's own name -> string store, saved by the host. Names starting
     * with "host." are the app's values, read only: host.view, host.wrist (poses),
     * host.hidden ("true"/"false"), host.theme ("dark"/"light"), host.accent ("#rrggbb"),
     * host.language ("ja"/"en"). */
    AspResult (*setting_get)(void* host_data, AspStr name, char* out, size_t* len);
    AspResult (*setting_set)(void* host_data, AspStr name, AspStr value);

    /* Actions: which input triggers them is up to the user's binding table.
     * default_binding is a hint such as "right/b/double", may be empty. */
    AspAction (*action_register)(void* host_data, AspStr id, AspStr display_name, AspStr default_binding);

    /* Overlays (this plugin's own screens) */
    AspOverlay (*overlay_create)(void* host_data, AspStr key, AspStr display_name);
    void (*overlay_destroy)(void* host_data, AspOverlay overlay);
    /* RGBA8, top-left first, premultiplied alpha. stride in bytes. */
    AspResult (*overlay_set_pixels)(void* host_data, AspOverlay overlay, const uint8_t* rgba,
                                   uint32_t width, uint32_t height, uint32_t stride);
    /* ID3D11Device* the host renders with, lent to the plugin: do not Release it, use its
     * immediate context only on the main thread and only during a callback (the host
     * resets the context state after each callback). Textures for
     * overlay_set_d3d11_texture must come from it, have SampleCount 1,
     * D3D11_BIND_SHADER_RESOURCE, and be 1..8192 pixels wide and high. RGBA8 or BGRA8:
     * other formats may not show (the host shares a copy with SteamVR). */
    void* (*overlay_get_d3d11_device)(void* host_data);
    AspResult (*overlay_set_d3d11_texture)(void* host_data, AspOverlay overlay, void* id3d11_texture2d);
    AspResult (*overlay_show)(void* host_data, AspOverlay overlay, int visible);
    /* A wish: the active layout plugin decides the final pose. */
    AspResult (*overlay_request_placement)(void* host_data, AspOverlay overlay, const AspPlacement* placement);

    /* Desktop panels, shown by the core */
    AspResult (*desktop_open_panel)(void* host_data, uint32_t monitor_index, const AspPlacement* placement,
                                   uint32_t* out_panel);
    AspResult (*desktop_close_panel)(void* host_data, uint32_t panel);

    /* Input sending (needs input_send = true in plugin.toml) */
    AspResult (*input_send_text)(void* host_data, AspStr text);
    /* Windows virtual-key code; down = 1 press, 0 release */
    AspResult (*input_send_key)(void* host_data, uint32_t virtual_key, int down);

    /* VR state */
    AspResult (*vr_get_pose)(void* host_data, AspAnchor which, AspPose* out);
    /* Controller battery, 0..1. UNAVAILABLE when unknown (not tracked, wired, no SteamVR). */
    AspResult (*vr_get_battery)(void* host_data, AspHand hand, float* out_fraction);

    /* Monitors. *count is the room in out (in) and the number of monitors (out);
     * TOO_SMALL when out is NULL or too short. */
    AspResult (*desktop_list_monitors)(void* host_data, AspMonitor* out, size_t* count);

    /* A key by its set-1 scan code (extended: E0-prefixed, e.g. arrows), as a hardware
     * keyboard would send it: the active layout and IME apply. Needs input_send. */
    AspResult (*input_send_scan)(void* host_data, uint32_t scan, int extended, int down);

    /* on = 1: this plugin post-processes every desktop panel; its filter() gets each new
     * frame. BUSY when another plugin already does. on = 0 stops. */
    AspResult (*desktop_set_filter)(void* host_data, int on);

    /* Opens Asprena's settings page as a VR panel in front of the user (for a menu's
     * "settings" button). Check size first: older hosts do not have it. */
    AspResult (*settings_open)(void* host_data);

    /* Windows a panel can show (as the taskbar lists them; not minimized ones), as opaque
     * handles. Like desktop_list_monitors: *count in = room, out = how many; TOO_SMALL
     * when out is NULL or too small. */
    AspResult (*desktop_list_windows)(void* host_data, uint64_t* out, size_t* count);
    /* A window's title, UTF-8 (like setting_get: TOO_SMALL gives the length needed).
     * NOT_FOUND when the window is gone. */
    AspResult (*desktop_window_title)(void* host_data, uint64_t window, uint8_t* out, size_t* len);
    /* Like desktop_open_panel, for one window. */
    AspResult (*desktop_open_window)(void* host_data, uint64_t window, const AspPlacement* placement, uint32_t* out_id);
    /* Cut fractions off a panel this plugin opened: left, top, right, bottom (0 = none).
     * INVALID when nothing would be left (each side below 1, left + right and top +
     * bottom below 0.95). NOT_FOUND for a panel the plugin did not open. */
    AspResult (*desktop_crop_panel)(void* host_data, uint32_t panel, float left, float top, float right, float bottom);
    /* Locked (1): grabbing does not move the panel. Unlocked (0) is the default. */
    AspResult (*desktop_lock_panel)(void* host_data, uint32_t panel, int32_t locked);
    /* Like desktop_open_window, but the controller ray on this panel does not move the
     * desktop cursor: where it points and its buttons and scrolling go to this plugin's
     * panel_pointer instead (for a window the plugin draws itself, e.g. off screen).
     * Such panels are not kept in profiles. */
    AspResult (*desktop_open_window_input)(void* host_data, uint64_t window, const AspPlacement* placement, uint32_t* out_id);
    /* 1: the user can grab this overlay and move it (and resize it with the stick) while
     * it is placed in ASP_ANCHOR_SPACE. The host then changes its placement; read it with
     * overlay_get_placement. 0 is the default. */
    AspResult (*overlay_set_grabbable)(void* host_data, AspOverlay overlay, int32_t grabbable);
    /* The overlay's placement now: the last one requested, or where the user moved it.
     * UNAVAILABLE when it has none. */
    AspResult (*overlay_get_placement)(void* host_data, AspOverlay overlay, AspPlacement* out);
    /* Hides every desktop panel except pinned ones, or shows them again in front of the
     * user. The reserved setting "host.hidden" ("true" / "false") tells which it is now. */
    AspResult (*desktop_toggle_panels)(void* host_data);

    /* ABI 2. Shows an Asprena notification (toast and the wrist menu's list), as its own
     * are. INVALID when n is NULL or n->size is smaller than this header's, or icon_file
     * is outside the plugin's folder. BUSY over 10 a second. Title, body and app_name are
     * cut to 256, 4000 and 64 characters. */
    AspResult (*notify)(void* host_data, const struct AspNotification* n);
    /* ABI 2. Plays "notification", "key_press", or a sound file (relative to the plugin's
     * folder, or absolute). volume 0..1, times the user's volume for that sound (keyboard
     * volume for "key_press", notification volume otherwise). NOT_FOUND for a file that
     * is not there. */
    AspResult (*sound_play)(void* host_data, AspStr name, float volume);

    /* ABI 2. Hosted plugins: a plugin that runs other plugins lists each of them on the
     * settings page like a plugin of its own (name, on/off, settings, restart, log).
     * manifest: TOML shaped like plugin.toml without abi and dll (id, name, version,
     * author, description, [[setting]]), and optionally approval = "unapproved" or
     * "changed": the page then shows it as not approved, with an approve button
     * (hosted_changed ASP_HOSTED_APPROVE; the hosting plugin does the approving). Sending the same id again updates it. INVALID for
     * a bad manifest, BUSY when another plugin has the id. The user's choices are kept in
     * this plugin's own settings: "<id>.enabled" ("true" / "false", default "false") and
     * "<id>.<key>"; hosted_changed tells when they change. */
    AspResult (*hosted_set)(void* host_data, AspStr manifest);
    /* ABI 2. What the settings page shows for a hosted plugin: running (1 / 0) and an
     * error (empty: none). NOT_FOUND for an id not set with hosted_set. */
    AspResult (*hosted_state)(void* host_data, AspStr id, int running, AspStr error);
    /* ABI 2. A log line shown under the hosted plugin (and in Asprena's log). */
    AspResult (*hosted_log)(void* host_data, AspStr id, AspLogLevel level, AspStr message);
    /* ABI 2. Shows Asprena's keyboard pinned in front of the user (it stays while the
     * panels are hidden), its keys going to the VR game as for a text field in the game;
     * show 0 puts it away again (also when the plugin stops). Ignored while another
     * plugin has it shown. */
    AspResult (*keyboard_show)(void* host_data, int show);
};

#define ASP_NOTIFY_INFO 0
#define ASP_NOTIFY_SUCCESS 1
#define ASP_NOTIFY_WARNING 2
#define ASP_NOTIFY_ERROR 3

#define ASP_HOSTED_SETTINGS 0
#define ASP_HOSTED_RESTART 1
#define ASP_HOSTED_APPROVE 2

typedef struct AspNotification {
    uint32_t size;            /* sizeof(AspNotification) */
    int32_t kind;             /* ASP_NOTIFY_* */
    AspStr title;
    AspStr body;
    AspStr app_name;           /* who it is from; empty: the plugin's name */
    AspStr icon_file;          /* relative path inside the plugin's folder; empty: its icon.png */
    AspStr sound_file;         /* played instead of the usual sound; empty: the usual one */
    float duration_s;         /* seconds on screen; 0: the user's setting */
    float sound_volume;       /* 0..1, for sound_file */
    int32_t accent;           /* 0xRRGGBB for the stripe; -1: the theme's */
} AspNotification;

/* One overlay's wish, given to a layout plugin. */
typedef struct AspLayoutRequest {
    AspOverlay overlay;
    AspPlacement placement;
    AspPose resolved;          /* the wish turned into standing space */
} AspLayoutRequest;

/* What a plugin gives the host. */
typedef struct AspPlugin {
    uint32_t size;            /* sizeof(AspPlugin) of the plugin */
    void* plugin_data;        /* passed back as the first argument */

    AspResult (*start)(void* plugin_data);
    void (*stop)(void* plugin_data);
    void (*frame)(void* plugin_data, double dt_seconds);
    /* pressed: 1 down, 0 up */
    void (*action)(void* plugin_data, AspAction action, int pressed);
    void (*pointer)(void* plugin_data, AspOverlay overlay, const AspPointerEvent* event);
    /* Layout plugins only: write one final standing-space pose per request. */
    void (*layout)(void* plugin_data, const AspLayoutRequest* requests, size_t count, AspPose* out_poses);
    /* Post-processing (after desktop_set_filter(1)): draw panel's frame src into dst.
     * Both are ID3D11Texture2D* on the host's D3D11 device, the same size,
     * DXGI_FORMAT_B8G8R8A8_UNORM; src can be read in shaders, dst is a render target.
     * Use the device's immediate context; do not keep the pointers after returning,
     * and do not Release them (the host owns both). */
    void (*filter)(void* plugin_data, uint32_t panel, void* src, void* dst);
    /* The ray on a panel opened with desktop_open_window_input. u, v: 0..1 across the
     * whole window. button: 0 left, 1 right, 2 middle. */
    void (*panel_pointer)(void* plugin_data, uint32_t panel, const AspPointerEvent* event);
    /* ABI 2. The user changed a hosted plugin (see hosted_set): what is
     * ASP_HOSTED_SETTINGS (turned on or off, or a setting: read them again) or
     * ASP_HOSTED_RESTART (its restart button) or ASP_HOSTED_APPROVE (its approve button). */
    void (*hosted_changed)(void* plugin_data, AspStr id, int what);
} AspPlugin;

/* The single export of a plugin DLL. Return NULL if abi_version is not supported. */
typedef const AspPlugin* (*AspPluginEntry)(const AspHost* host, uint32_t abi_version);
#define ASP_PLUGIN_ENTRY_NAME "asprena_plugin_entry"

#ifdef __cplusplus
}
#endif
#endif
