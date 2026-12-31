//! Asprena plugins (C ABI, docs/asprena_plugin.h): discovery, loading, and the host
//! functions they call. A plugin is a folder with a `plugin.toml` that has an `abi` key and
//! a DLL; folders without `abi` are the older process plugins (plugins.rs).
//! Everything here runs on the app's main thread, except `post`, `time_seconds` and
//! `log` (which falls back to the app's log from another thread); any other host
//! function called from another thread is refused (`ctx` checks the thread).
//!
//! Host functions not wired to the app yet answer `ASP_ERR_UNAVAILABLE` (plugins already
//! handle it: it is also the answer while SteamVR is not running).

pub use asprena_plugin::abi;

pub mod crash;
mod view;
pub use view::keep_in_view;
mod desktop;
mod filter;
use filter::*;
mod notify;
mod hosted;
pub use hosted::{Hosted, HostedManifest};
use hosted::*;
pub use notify::{NoteRequest, SoundRequest};
pub(crate) use notify::inside_folder;
use notify::*;
pub use desktop::PanelRequest;
use desktop::*;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D};

use abi::*;

/// The id the app keeps for its own things (no plugin may use it).
pub const HOST_OWNER: &str = "asprena.host";
/// Log lines kept per plugin (for the settings page).
const LOG_LINES: usize = 200;
/// A call into a plugin that takes this long is logged (the whole app waits for it).
const SLOW_CALL: Duration = Duration::from_millis(250);
/// At most one such warning per plugin in this time.
const SLOW_WARN_EVERY: Duration = Duration::from_secs(60);

/// How long to wait before retrying something that keeps failing (a screen
/// upload, a settings save): `base`, doubling per failure, at most `cap`. A
/// failure that will not heal (no device, a read-only folder) must not be
/// retried every frame or every second for as long as the app runs.
fn retry_delay(failures: u32, base: Duration, cap: Duration) -> Duration {
    (base * (1u32 << failures.saturating_sub(1).min(16))).min(cap)
}

/// True when `plugin.toml` (its text) is one of these plugins (it has a top-level `abi`).
pub fn is_abi_manifest(text: &str) -> bool {
    toml::from_str::<toml::Value>(text).map(|v| v.get("abi").is_some()).unwrap_or(false)
}

/// `plugin.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub abi: u32,
    pub dll: String,
    /// Declares use of input_send_text / input_send_key / input_send_scan.
    #[serde(default)]
    pub input_send: bool,
    /// Can act as the layout plugin.
    #[serde(default)]
    pub layout: bool,
    /// Settings the plugin reads, for the settings screen (`[[setting]]` tables).
    #[serde(default, rename = "setting")]
    pub settings: Vec<SettingSpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingKind {
    #[default]
    Text,
    Number,
    Integer,
    Bool,
    Choice,
    /// "#rrggbb"
    Color,
}

/// One `[[setting]]` in plugin.toml.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingSpec {
    pub key: String,
    pub label: String,
    /// The label in Japanese / English; the settings page shows the one for its
    /// language and falls back to `label` (older plugins have only `label`).
    #[serde(default)]
    pub label_ja: Option<String>,
    #[serde(default)]
    pub label_en: Option<String>,
    #[serde(default)]
    pub kind: SettingKind,
    /// The value the plugin uses when the setting is not saved.
    pub default: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// For `choice`: the stored values, and what to show for each (same order; optional).
    #[serde(default)]
    pub choices: Vec<String>,
    #[serde(default)]
    pub choice_labels: Vec<String>,
    /// `choice_labels` in Japanese / English, same order; a missing or empty entry
    /// falls back to `choice_labels`, then to the choice itself.
    #[serde(default)]
    pub choice_labels_ja: Vec<String>,
    #[serde(default)]
    pub choice_labels_en: Vec<String>,
    /// Shown under the setting.
    #[serde(default)]
    pub description: String,
    /// Slider step for number and integer (none: the page's own).
    pub step: Option<f64>,
    /// Shown after the value (e.g. "%").
    #[serde(default)]
    pub unit: String,
    /// The plugin rereads it while running. Otherwise a change reloads the plugin.
    #[serde(default)]
    pub live: bool,
}

impl SettingSpec {
    /// Drops bounds that cannot bound a value: a NaN side (TOML accepts
    /// `nan`), or a min above the max, where neither side can be trusted.
    /// Left in, they panic `f64::clamp` when the setting is saved and
    /// break the settings page's slider — a typo in plugin.toml taking
    /// the whole app down. No bound is the safe reading.
    pub(crate) fn drop_bad_range(&mut self) {
        if self.min.is_some_and(|v| v.is_nan()) {
            self.min = None;
        }
        if self.max.is_some_and(|v| v.is_nan()) {
            self.max = None;
        }
        if matches!((self.min, self.max), (Some(lo), Some(hi)) if lo > hi) {
            self.min = None;
            self.max = None;
        }
    }
}

/// Entrance checks for setting specs from plugin.toml: bad min/max go
/// through `drop_bad_range`, a step that is not a
/// positive finite number becomes none, and a number default that is unreadable or non-finite becomes
/// its min or 0, so NaN/inf never reaches the settings page. The
/// plugin itself still reads its own default text; this only guards
/// our side.
pub(super) fn sanitize_settings(settings: &mut [SettingSpec]) {
    for s in settings {
        s.drop_bad_range();
        if s.step.is_some_and(|v| !v.is_finite() || v <= 0.0) {
            s.step = None;
        }
        if s.kind == SettingKind::Number
            && !s.default.trim().parse::<f64>().is_ok_and(|f| f.is_finite())
        {
            s.default = s.min.filter(|m| m.is_finite()).map(|m| m.to_string()).unwrap_or_else(|| "0".into());
        }
    }
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Manifest> {
        let mut m: Manifest = toml::from_str(text)?;
        sanitize_settings(&mut m.settings);
        // The crash file records the id in a fixed 160-byte line (crash.rs) and the
        // settings file is named after it: an id too long for either would silently
        // never match again. 128 fits both with room to spare.
        if !crate::approval::valid_id(&m.id) {
            bail!("id must be 1 to 128 of a-z, 0-9, '.', '_' or '-', with no '.' at either end: {:?}", m.id);
        }
        for s in &m.settings {
            if s.kind == SettingKind::Choice && !s.choices.contains(&s.default) {
                bail!("setting {}: the default {:?} is not one of the choices", s.key, s.default);
            }
        }
        // A bare file name ending in .dll: no folder, no drive ("C:x.dll" would leave the
        // plugin folder), no stream ("a.dll:s").
        let bare = Path::new(&m.dll).file_name().is_some_and(|n| n == m.dll.as_str());
        if !bare || m.dll.contains(['/', '\\', ':']) || m.dll.contains("..") || !m.dll.to_ascii_lowercase().ends_with(".dll") {
            bail!("dll must be a .dll file name inside the plugin folder: {:?}", m.dll);
        }
        Ok(m)
    }
}

/// A function a plugin asked to run on the main thread.
struct Posted {
    f: unsafe extern "C" fn(*mut c_void),
    user: *mut c_void,
    /// The load it came from (`Handle::gen`): a plugin's posts go when it stops.
    gen: u64,
}
// The plugin promises `user` may be handed to the main thread (that is what post is for).
unsafe impl Send for Posted {}

static NEXT_GEN: AtomicU64 = AtomicU64::new(1);

/// What `host_data` points to: one per load, never freed (a few dozen bytes per load), so
/// a plugin thread that calls the host after its plugin stopped reads nothing freed.
/// `post` and `time_seconds` use only this; every other function reaches the plugin's
/// `Ctx` through it, from the main thread only, and only while the plugin is loaded.
pub(crate) struct Handle {
    /// The plugin's Ctx; null once it stopped.
    ctx: AtomicPtr<Ctx>,
    gen: u64,
    id: String,
    main: ThreadId,
    start: Instant,
    /// Shared queue; `alive` is read and written with its lock held.
    posted: Arc<Mutex<Vec<Posted>>>,
    alive: AtomicBool,
    /// A wrong-thread call was logged once.
    warned: AtomicBool,
    /// Panics the plugin caught and logged ("panic in ...") this run.
    panics: AtomicU32,
}

impl Handle {
    fn new(ctx: *const Ctx, id: &str, shared: &Shared) -> &'static Handle {
        Box::leak(Box::new(Handle {
            ctx: AtomicPtr::new(ctx as *mut Ctx),
            gen: NEXT_GEN.fetch_add(1, Ordering::Relaxed),
            id: id.to_string(),
            main: std::thread::current().id(),
            start: shared.start,
            posted: shared.posted.clone(),
            alive: AtomicBool::new(true),
            warned: AtomicBool::new(false),
            panics: AtomicU32::new(0),
        }))
    }

    fn as_host_data(&'static self) -> HostData {
        self as *const Handle as HostData
    }

    /// The plugin stopped: no more posts are taken, the ones not run yet are dropped, and
    /// host calls are refused.
    fn retire(&self) {
        let mut q = self.posted.lock().unwrap_or_else(|e| e.into_inner());
        self.alive.store(false, Ordering::Release);
        q.retain(|p| p.gen != self.gen);
        drop(q);
        self.ctx.store(std::ptr::null_mut(), Ordering::Release);
    }
}

/// State shared by all plugins.
pub struct Shared {
    start: Instant,
    posted: Arc<Mutex<Vec<Posted>>>,
    next_action: Cell<AspAction>,
    /// Registered actions: handle -> (plugin id, action id, display name, default binding).
    pub actions: RefCell<BTreeMap<AspAction, (String, String, String, String)>>,
    /// Counts changes of `actions` (so callers copy the list only when it changed).
    actions_changed: Cell<u64>,
    /// Counts changes that affect `Plugins::views` (so callers rebuild only when needed).
    views_changed: Cell<u64>,
    /// Folder for `plugin-settings/<id>.toml` (None: keep settings in memory only).
    config: Option<PathBuf>,
    /// The last lines each plugin logged.
    logs: RefCell<BTreeMap<String, VecDeque<String>>>,
    next_overlay: Cell<AspOverlay>,
    /// Plugin screens. The deck shows them as SteamVR overlays (deck.rs).
    overlays: RefCell<BTreeMap<AspOverlay, OverlayRec>>,
    /// The D3D11 device plugins draw with: the renderer's own (filter.rs set_device), so
    /// filter textures need no copy. Its state is reset after every call into a plugin
    /// (`Plugins::call`). Created here only when there is no renderer (tests).
    device: RefCell<Option<(ID3D11Device, ID3D11DeviceContext)>>,
    /// Head, left hand, right hand (standing space; the hands' device bodies), set each frame.
    poses: Cell<[Option<asprena_core::math::Pose>; 3]>,
    /// Controller battery (left, right), 0..1.
    battery: Cell<[Option<f32>; 2]>,
    /// The reserved settings `host.*` the app has filled in (set each frame).
    host_values: RefCell<BTreeMap<String, String>>,
    /// Reusable buffer for formatting `host.view` / `host.wrist` poses.
    pose_scratch: RefCell<String>,
    /// A plugin asked for the settings page (settings_open).
    settings_requested: Cell<bool>,
    /// Desktop panels plugins opened (desktop.rs).
    desktop: desktop::Desktop,
    /// Keys plugins sent, for the app to send.
    keys: RefCell<Vec<KeyRequest>>,
    /// Post-processing (filter.rs).
    filter: filter::Filter,
    /// Notifications and sounds (notify.rs).
    notes: RefCell<Vec<NoteRequest>>,
    sounds: RefCell<Vec<SoundRequest>>,
    /// Plugins run by plugins (hosted.rs).
    hosted: RefCell<Vec<Hosted>>,
    /// Plugins asking to show (true) or put away (false) the keyboard, by plugin id.
    keyboard: RefCell<Vec<(String, bool)>>,
}

impl Shared {
    pub(super) fn mark_views_changed(&self) {
        self.views_changed.set(self.views_changed.get().wrapping_add(1));
    }
}

pub enum Content {
    None,
    /// Tightly packed RGBA8, premultiplied.
    Pixels { width: u32, height: u32, data: Vec<u8> },
    Texture(ID3D11Texture2D),
}

pub struct OverlayRec {
    pub owner: String,
    /// `<plugin id>.<plugin's key>` (unique).
    pub key: String,
    pub name: String,
    pub content: Content,
    pub content_dirty: bool,
    /// Uploads that failed in a row (logged on the first): new pixels do not
    /// reset this, or a plugin redrawing every frame would retry and warn
    /// every frame. Only a success (or switching to a texture) clears it.
    upload_failures: u32,
    /// When a failed upload may be tried again (retry_delay).
    upload_retry_at: Option<Instant>,
    pub visible: bool,
    pub placement: Option<AspPlacement>,
    /// The user can grab and move it (while it is placed in space).
    pub grabbable: bool,
    /// The texture `Pixels` were copied into (the app's, on the plugin device).
    uploaded: Option<(ID3D11Texture2D, u32, u32)>,
}

/// A plugin screen as the deck needs it this frame.
pub struct Screen {
    pub handle: AspOverlay,
    /// `<plugin id>.<plugin's key>`.
    pub key: String,
    pub name: String,
    pub visible: bool,
    pub placement: Option<AspPlacement>,
    pub grabbable: bool,
    pub texture: Option<ID3D11Texture2D>,
    /// The texture is new or was redrawn since the last call.
    pub changed: bool,
    /// Height / width of the texture (0 without one).
    pub aspect: f32,
}

/// Per-plugin data behind `host_data`. Boxed: its address must not move.
pub struct Ctx {
    manifest: Manifest,
    /// The plugin's folder.
    dir: PathBuf,
    shared: Rc<Shared>,
    settings: RefCell<BTreeMap<String, String>>,
    settings_dirty: Cell<bool>,
    /// Saves that failed in a row (logged on the first), and when the periodic
    /// saver may try again (retry_delay). A save asked for outright (the user
    /// changed a setting, the plugin is going away) ignores the wait.
    save_failures: Cell<u32>,
    save_retry_at: Cell<Option<Instant>>,
    /// Notifications sent in the current second: (when it began, how many).
    note_window: Cell<(Instant, u32)>,
    /// The plugin table has a `filter` callback. True until the table is read
    /// (entry may claim the filter before returning it); set from the table before
    /// `start` runs, and an entry-time claim by a plugin without one is released.
    has_filter: Cell<bool>,
}

impl Ctx {
    /// `<config>/plugin-settings/<id>.toml`.
    fn settings_path(&self) -> Option<PathBuf> {
        Some(self.shared.config.as_ref()?.join("plugin-settings").join(format!("{}.toml", self.manifest.id)))
    }

    fn load_settings(&self) {
        let Some(path) = self.settings_path() else { return };
        let Ok(text) = std::fs::read_to_string(&path) else { return };
        match toml::from_str::<BTreeMap<String, String>>(&text) {
            Ok(m) => *self.settings.borrow_mut() = m,
            Err(e) => log::warn!("{}: {e} (starting with empty settings)", path.display()),
        }
    }

    /// `force`: try now even inside the failure backoff (see save_failures).
    fn save_settings(&self, force: bool) {
        if !self.settings_dirty.get() {
            return;
        }
        if !force && self.save_retry_at.get().is_some_and(|t| Instant::now() < t) {
            return; // still dirty: a later periodic save tries again
        }
        self.settings_dirty.set(false);
        let Some(path) = self.settings_path() else { return };
        let r = (|| -> Result<()> {
            asprena_core::safefs::create_dir_all_guarded(path.parent().unwrap(), crate::elevation::is_elevated())?;
            let text = toml::to_string(&*self.settings.borrow())?;
            // Write then rename, so a crash never leaves half a file (and no link is
            // written through; safefs.rs).
            asprena_core::safefs::write_replace_guarded(&path, text.as_bytes(), crate::elevation::is_elevated())?;
            Ok(())
        })();
        match r {
            Ok(()) => {
                self.save_failures.set(0);
                self.save_retry_at.set(None);
            }
            Err(e) => {
                // Still dirty, so the change is not lost on a transient failure;
                // the periodic saver retries after a growing wait instead of
                // writing at a read-only folder every second.
                self.settings_dirty.set(true);
                let failures = self.save_failures.get().saturating_add(1);
                self.save_failures.set(failures);
                self.save_retry_at.set(Some(Instant::now() + retry_delay(failures, Duration::from_secs(1), Duration::from_secs(30))));
                if failures == 1 {
                    log::error!("saving {}: {e:#}", path.display());
                }
            }
        }
    }
}

pub struct Plugin {
    pub manifest: Manifest,
    /// The folder it was loaded from (to load it again; in admin mode the
    /// approved copy).
    pub dir: PathBuf,
    /// The user's folder it came from (the same as `dir` outside admin mode).
    pub source: PathBuf,
    table: PluginTable,
    handle: &'static Handle,
    /// When a slow call was last logged.
    slow_warned: Cell<Option<Instant>>,
    // Order matters for drop: `_host` and `ctx` stay valid until `Drop::drop`
    // unloads `_lib` (and if `_lib` is ever dropped directly, it goes last).
    _host: Box<AspHost>,
    ctx: Box<Ctx>,
    _lib: crate::dll::Dll,
    /// The DLL's module handle (for the crash handler).
    module: usize,
    started: bool,
}

impl Drop for Plugin {
    fn drop(&mut self) {
        // Normally stopped and retired already (Plugins::unload).
        if self.started {
            if let Some(f) = self.table.stop {
                let _c = crash::Calling::enter(&self.handle.id);
                unsafe { f(self.table.plugin_data) };
            }
        }
        self.handle.retire();
        // What it ran goes with it.
        let mut hosted = self.ctx.shared.hosted.borrow_mut();
        let before = hosted.len();
        hosted.retain(|x| x.parent != self.manifest.id);
        if hosted.len() != before {
            self.ctx.shared.mark_views_changed();
        }
        // A keyboard it showed is put away.
        self.ctx.shared.keyboard.borrow_mut().push((self.manifest.id.clone(), false));
        self.ctx.save_settings(true);
        // Unload while `_host` and `ctx` are still alive (already retired and saved):
        // the handle is already retired, so host calls from DllMain(DLL_PROCESS_DETACH)
        // are refused or fall back to plain logging,
        // and `Calling` attributes any DETACH crash to this plugin. When `keep_loaded` was
        // set at exit, `unload` is a no-op and the module stays registered for stray threads.
        let unloaded = {
            let _c = crash::Calling::enter(&self.handle.id);
            self._lib.unload()
        };
        if unloaded {
            crash::remove_module(self.module);
        }
    }
}

/// A plugin found but not running: turned off by the user, or it failed to load.
#[derive(Debug, Clone)]
pub struct NotRunning {
    pub id: String,
    pub name: String,
    pub dir: PathBuf,
    /// None: the user turned it off.
    pub error: Option<String>,
    /// Its plugin.toml, when it could be read.
    pub manifest: Option<Manifest>,
    /// Not approved, or in normal mode not allowed (Some(true): approved once, then
    /// changed).
    pub unapproved: Option<bool>,
}

/// Two paths naming the same folder, as Windows itself would read them: case,
/// separator direction, a trailing separator, a `.` component and the `\\?\`
/// verbatim prefix do not matter. Lexical only, never canonicalised: resolving a
/// junction or symlink could make an untrusted folder compare equal to a trusted
/// one, which would widen the approval gate. `..` is likewise left as written (a
/// junction in between makes lexical resolution wrong), and a relative path never
/// equals a rooted or UNC one.
///
/// This decides the approval gate's trusted folders, so anything doubtful reads
/// as "not the same" (the plugin then needs approval, as an untrusted one does):
/// a name that is not valid UTF-16 text, a drive-relative `C:foo` (not `C:\foo`),
/// a verbatim path whose `.` or doubled separators Windows would not resolve,
/// `//?/...` or a mixed-separator UNC (only a literal `\\?\` is verbatim), a
/// device path (`\\.\...`), a verbatim volume path, and a `:` anywhere but the
/// drive letter (a stream name, or a drive letter where no drive belongs).
fn same_path(a: &Path, b: &Path) -> bool {
    fn norm(p: &Path) -> Option<String> {
        // Not to_string_lossy: two different names with unpaired surrogates
        // would both come out with U+FFFD and compare equal.
        // One-to-one only, as NTFS case folding is: to_lowercase would expand
        // İ (U+0130) into i + combining dot and collide two different folders.
        let lower: String = p
            .to_str()?
            .chars()
            .map(|c| {
                let mut it = c.to_lowercase();
                match (it.next(), it.next()) {
                    (Some(one), None) => one,
                    _ => c,
                }
            })
            .collect();
        let drive = |s: &str| {
            let b = s.as_bytes();
            b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
        };
        // (kind, body, verbatim): the kind keeps the forms Windows reads
        // differently apart even when the components come out the same.
        let (kind, body, verbatim): (&str, String, bool) = if let Some(r) = lower.strip_prefix("\\\\?\\") {
            // Verbatim, and only in the two forms that name a plain folder.
            if let Some(r) = r.strip_prefix("unc\\") {
                ("unc", r.to_string(), true)
            } else if drive(r) && r[2..].starts_with('\\') {
                ("drive", r.to_string(), true)
            } else {
                return None;
            }
        } else if lower.starts_with("\\\\") {
            let r = &lower[2..];
            // A device path (\\.\..., also written \\./...), a prefix that is
            // not the literal verbatim one handled above, and an empty server
            // (\\\srv, \\/srv) are not a UNC folder: the component cleanup
            // below would erase the difference and match one.
            if r.is_empty()
                || r.starts_with(['\\', '/', '?'])
                || r == "."
                || r.starts_with(".\\")
                || r.starts_with("./")
            {
                return None;
            }
            ("unc", r.replace('/', "\\"), false)
        } else if lower.starts_with("//") || lower.starts_with("\\/") || lower.starts_with("/\\") {
            return None; // not how a UNC or verbatim path is written
        } else {
            let s = lower.replace('/', "\\");
            if let Some(r) = s.strip_prefix('\\') {
                ("rooted", r.to_string(), false)
            } else if drive(&s) {
                // `C:\foo` is rooted on the drive; `C:foo` and `C:` are relative
                // to wherever that drive currently points, which this lexical
                // comparison cannot know, so they never match (not even
                // themselves): approval decides instead.
                if !s[2..].starts_with('\\') {
                    return None;
                }
                ("drive", s, false)
            } else {
                ("relative", s, false)
            }
        };
        let mut parts: Vec<&str> = body.split('\\').collect();
        if parts.last() == Some(&"") {
            parts.pop(); // a trailing separator names the same folder
        }
        if !verbatim {
            // Windows resolves these away outside a verbatim path; inside one
            // they are literal, so they stay and simply will not match.
            parts.retain(|c| !c.is_empty() && *c != ".");
        }
        // A `:` belongs only in the drive letter of a drive path.
        let first = usize::from(kind == "drive");
        if parts[first..].iter().any(|c| c.contains(':')) {
            return None;
        }
        Some(format!("{kind}\0{}", parts.join("\\")))
    }
    match (norm(a), norm(b)) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

pub struct Plugins {
    shared: Rc<Shared>,
    pub loaded: Vec<Plugin>,
    pub not_running: Vec<NotRunning>,
    /// Plugins are switched off as a whole: they are found, but none is loaded.
    pub all_off: bool,
    last_frame: Instant,
    last_save: Instant,
    /// Admin mode: only approved copies load (approval.rs), except plugins in
    /// these folders (beside an exe under Program Files).
    admin: Option<Vec<PathBuf>>,
    /// Normal mode: only plugins the user allowed load (approval.rs, kept in this
    /// config folder), except plugins in these folders (beside the exe).
    user_gate: Option<(PathBuf, Vec<PathBuf>)>,
    /// Admin mode: whether each plugin has an approved copy (read from its record
    /// once; approvals and revokes end in a reload, which forgets these).
    revocable: RefCell<BTreeMap<String, bool>>,
}

impl Plugins {
    /// `config`: folder for saved plugin settings (None: keep them in memory only).
    pub fn new(config: Option<PathBuf>) -> Self {
        Self {
            shared: Rc::new(Shared {
                start: Instant::now(),
                posted: Arc::new(Mutex::new(Vec::new())),
                next_action: Cell::new(1),
                actions: RefCell::new(BTreeMap::new()),
                actions_changed: Cell::new(0),
                views_changed: Cell::new(0),
                config,
                logs: RefCell::new(BTreeMap::new()),
                next_overlay: Cell::new(1),
                overlays: RefCell::new(BTreeMap::new()),
                device: RefCell::new(None),
                poses: Cell::new([None; 3]),
                battery: Cell::new([None; 2]),
                host_values: RefCell::new(BTreeMap::new()),
                pose_scratch: RefCell::new(String::new()),
                settings_requested: Cell::new(false),
                desktop: Default::default(),
                keys: RefCell::new(Vec::new()),
                filter: Default::default(),
                notes: RefCell::new(Vec::new()),
                sounds: RefCell::new(Vec::new()),
                hosted: RefCell::new(Vec::new()),
                keyboard: RefCell::new(Vec::new()),
            }),
            loaded: Vec::new(),
            not_running: Vec::new(),
            all_off: false,
            last_frame: Instant::now(),
            last_save: Instant::now(),
            admin: None,
            user_gate: None,
            revocable: RefCell::new(BTreeMap::new()),
        }
    }

    /// Whether `id` has an approved copy that can be revoked (admin mode).
    fn revocable(&self, id: &str) -> bool {
        if let Some(r) = self.revocable.borrow().get(id) {
            return *r;
        }
        let r = crate::approval::approved_sha(id).is_some();
        self.revocable.borrow_mut().insert(id.to_string(), r);
        r
    }

    /// Admin mode: from now on load only approved plugins, and plugins in
    /// `trusted` folders as they are.
    pub fn set_admin(&mut self, trusted: Vec<PathBuf>) {
        self.admin = Some(trusted);
        self.shared.mark_views_changed();
    }

    /// Normal mode: from now on load only plugins the user allowed (kept in
    /// `config_dir`), and plugins in `trusted` folders as they are.
    pub fn set_user_gate(&mut self, config_dir: PathBuf, trusted: Vec<PathBuf>) {
        self.user_gate = Some((config_dir, trusted));
    }

    pub fn is_admin(&self) -> bool {
        self.admin.is_some()
    }

    /// Normal mode: the folder that keeps what the user allowed.
    pub fn user_gate_dir(&self) -> Option<&Path> {
        self.user_gate.as_ref().map(|g| g.0.as_path())
    }

    /// Where to load the plugin in `dir` from: `dir` itself, or in admin mode
    /// its approved copy. Err(changed) when it is not approved (or not allowed).
    #[allow(clippy::result_unit_err)]
    pub fn load_dir_for(&self, dir: &Path, id: &str) -> std::result::Result<PathBuf, bool> {
        self.load_dir_for_with(dir, id, &mut None)
    }

    fn load_dir_for_with(
        &self,
        dir: &Path,
        id: &str,
        user_records: &mut Option<Vec<crate::approval::Record>>,
    ) -> std::result::Result<PathBuf, bool> {
        let in_trusted = |trusted: &[PathBuf]| dir.parent().is_some_and(|p| trusted.iter().any(|t| same_path(t, p)));
        let check = match (&self.admin, &self.user_gate) {
            (Some(trusted), _) => {
                if in_trusted(trusted) {
                    return Ok(dir.to_path_buf());
                }
                let res = crate::approval::check(dir, id);
                if matches!(res, crate::approval::Check::Approved(_) | crate::approval::Check::Changed) {
                    self.revocable.borrow_mut().insert(id.to_string(), true);
                }
                res
            }
            (None, Some((config, trusted))) => {
                if in_trusted(trusted) {
                    return Ok(dir.to_path_buf());
                }
                let records = user_records.get_or_insert_with(|| crate::approval::load_user_records(config));
                crate::approval::user_check_with(records, dir, id)
            }
            (None, None) => return Ok(dir.to_path_buf()),
        };
        match check {
            crate::approval::Check::Approved(copy) => Ok(copy),
            crate::approval::Check::NotApproved => Err(false),
            crate::approval::Check::Changed => Err(true),
        }
    }

    /// Loads every `<dir>/*/plugin.toml` that has an `abi` key, in each of `dirs` (an id
    /// found twice keeps the first). Plugins in `disabled` are found but not loaded.
    /// Problems with one plugin are logged and kept in `not_running`.
    pub fn load_dirs(&mut self, dirs: &[PathBuf], disabled: &[String]) {
        let mut user_records = None;
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(dir) else { continue };
            let mut found: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect();
            found.sort();
            for d in found {
                let name = d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if name.starts_with('_') || name.starts_with('.') {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(d.join("plugin.toml")) else { continue };
                let parsed = match Manifest::parse(&text) {
                    Ok(m) => Ok(m),
                    Err(e) => {
                        if !is_abi_manifest(&text) {
                            continue;
                        }
                        Err(e)
                    }
                };
                let manifest = parsed.as_ref().ok().cloned();
                let id = manifest.as_ref().map_or_else(|| name.clone(), |m| m.id.clone());
                if self.knows(&id) {
                    log::warn!("plugin {id} at {} skipped: the id is taken", d.display());
                    continue;
                }
                if self.all_off || disabled.contains(&id) {
                    log::info!("plugin {id} is turned off");
                    let name = manifest.as_ref().map_or_else(|| id.clone(), |m| m.name.clone());
                    self.not_running.push(NotRunning { id, name, dir: d, error: None, manifest, unapproved: None });
                    self.shared.mark_views_changed();
                    continue;
                }
                let from = match self.load_dir_for_with(&d, &id, &mut user_records) {
                    Ok(from) => from,
                    Err(changed) => {
                        log::warn!("plugin {id}: not approved{}", if changed { " (changed)" } else { "" });
                        let name = manifest.as_ref().map_or_else(|| id.clone(), |m| m.name.clone());
                        self.not_running.push(NotRunning { id, name, dir: d, error: None, manifest, unapproved: Some(changed) });
                        self.shared.mark_views_changed();
                        continue;
                    }
                };
                let load_res = if from == d {
                    match parsed {
                        Ok(m) => self.load_with_manifest(&from, m),
                        Err(e) => Err(e).context("plugin.toml"),
                    }
                } else {
                    // Admin mode approved copy: always read plugin.toml from the approved copy.
                    self.load(&from)
                };
                match load_res {
                    Ok(()) => self.set_source(&id, &d),
                    Err(e) => {
                        log::error!("plugin {}: {e:#}", from.display());
                        let name = manifest.as_ref().map_or_else(|| id.clone(), |m| m.name.clone());
                        self.not_running.push(NotRunning { id, name, dir: d, error: Some(format!("{e:#}")), manifest, unapproved: None });
                        self.shared.mark_views_changed();
                    }
                }
            }
        }
    }

    fn set_source(&mut self, id: &str, source: &Path) {
        if let Some(p) = self.loaded.iter_mut().find(|p| p.manifest.id == id) {
            p.source = source.to_path_buf();
            self.shared.mark_views_changed();
        }
    }

    fn knows(&self, id: &str) -> bool {
        self.loaded.iter().any(|p| p.manifest.id == id) || self.not_running.iter().any(|p| p.id == id)
    }

    pub fn load(&mut self, dir: &Path) -> Result<()> {
        let text = std::fs::read_to_string(dir.join("plugin.toml")).context("reading plugin.toml")?;
        let manifest = Manifest::parse(&text).context("plugin.toml")?;
        self.load_with_manifest(dir, manifest)
    }

    fn load_with_manifest(&mut self, dir: &Path, manifest: Manifest) -> Result<()> {
        if !(ASP_ABI_VERSION_MIN..=ASP_ABI_VERSION).contains(&manifest.abi) {
            bail!("{} was built for ABI {}, this app speaks {} to {}", manifest.id, manifest.abi, ASP_ABI_VERSION_MIN, ASP_ABI_VERSION);
        }
        if manifest.id == HOST_OWNER {
            bail!("the id {HOST_OWNER} is the app's own");
        }
        if self.loaded.iter().any(|p| p.manifest.id == manifest.id) {
            bail!("another plugin already uses the id {}", manifest.id);
        }
        let ctx = Box::new(Ctx {
            manifest: manifest.clone(),
            dir: dir.to_path_buf(),
            shared: self.shared.clone(),
            settings: RefCell::new(BTreeMap::new()),
            settings_dirty: Cell::new(false),
            save_failures: Cell::new(0),
            save_retry_at: Cell::new(None),
            note_window: Cell::new((Instant::now(), 0)),
            has_filter: Cell::new(true),
        });
        ctx.load_settings();
        let handle = Handle::new(&*ctx, &manifest.id, &self.shared);
        let host = Box::new(AspHost {
            size: std::mem::size_of::<AspHost>() as u32,
            abi_version: ASP_ABI_VERSION,
            host_data: handle.as_host_data(),
            log: host_log,
            post: host_post,
            time_seconds: host_time_seconds,
            setting_get: host_setting_get,
            setting_set: host_setting_set,
            action_register: host_action_register,
            overlay_create: host_overlay_create,
            overlay_destroy: host_overlay_destroy,
            overlay_set_pixels: host_overlay_set_pixels,
            overlay_get_d3d11_device: host_overlay_get_d3d11_device,
            overlay_set_d3d11_texture: host_overlay_set_d3d11_texture,
            overlay_show: host_overlay_show,
            overlay_request_placement: host_overlay_request_placement,
            desktop_open_panel: host_desktop_open_panel,
            desktop_close_panel: host_desktop_close_panel,
            input_send_text: host_input_send_text,
            input_send_key: host_input_send_key,
            vr_get_pose: host_vr_get_pose,
            vr_get_battery: host_vr_get_battery,
            desktop_list_monitors: host_desktop_list_monitors,
            input_send_scan: host_input_send_scan,
            desktop_set_filter: host_desktop_set_filter,
            settings_open: host_settings_open,
            desktop_list_windows: host_desktop_list_windows,
            desktop_window_title: host_desktop_window_title,
            desktop_open_window: host_desktop_open_window,
            desktop_crop_panel: host_desktop_crop_panel,
            desktop_lock_panel: host_desktop_lock_panel,
            desktop_open_window_input: host_desktop_open_window_input,
            overlay_set_grabbable: host_overlay_set_grabbable,
            overlay_get_placement: host_overlay_get_placement,
            desktop_toggle_panels: host_desktop_toggle_panels,
            notify: host_notify,
            sound_play: host_sound_play,
            hosted_set: host_hosted_set,
            hosted_state: host_hosted_state,
            hosted_log: host_hosted_log,
            keyboard_show: host_keyboard_show,
        });
        // A full path: the search flags below need one (a relative plugin folder in the
        // settings would otherwise fail).
        let dll = std::path::absolute(dir.join(&manifest.dll)).with_context(|| format!("{}", dir.display()))?;
        // What the DLL needs comes from its own folder first. Admin mode: then System32
        // only. Otherwise: then the app's folder and System32 (main.rs), never the
        // current folder or PATH.
        const SEARCH_DLL_LOAD_DIR: u32 = 0x100;
        const SEARCH_SYSTEM32: u32 = 0x800;
        const SEARCH_DEFAULT_DIRS: u32 = 0x1000;
        let flags = SEARCH_DLL_LOAD_DIR | if self.admin.is_some() { SEARCH_SYSTEM32 } else { SEARCH_DEFAULT_DIRS };
        let lib = {
            // Attribute crashes during DllMain(DLL_PROCESS_ATTACH) and static init
            // (including dependency DLLs loaded by it) to this plugin.
            let _c = crash::Calling::enter(&handle.id);
            unsafe { crate::dll::Dll::load(&dll, flags) }
        }
        .map(|l| {
            // Known before its entry point runs, so a crash in it is put down to it.
            crash::add_module(l.handle(), &manifest.id);
            (l.handle(), l)
        });
        let (module, mut lib) = match lib {
            Ok(l) => l,
            Err(e) => {
                handle.retire();
                return Err(e);
            }
        };
        let table = unsafe {
            (|| {
                let entry: AspPluginEntry =
                    lib.get(ENTRY_NAME).context("the DLL does not export asprena_plugin_entry")?;
                // The version it was built for (the table is the same; its size tells what is there).
                let p = {
                    let _c = crash::Calling::enter(&handle.id);
                    entry(&*host, manifest.abi)
                };
                if p.is_null() {
                    bail!("{} refused ABI version {}", manifest.id, manifest.abi);
                }
                PluginTable::read(p).ok_or_else(|| anyhow!("{}: plugin table too small", manifest.id))
            })()
        };
        let table = match table {
            Ok(t) => t,
            Err(e) => {
                handle.retire();
                self.forget(&manifest.id);
                self.reset_device_state();
                let unloaded = {
                    let _c = crash::Calling::enter(&handle.id);
                    lib.unload()
                };
                if unloaded {
                    crash::remove_module(module);
                }
                return Err(e);
            }
        };
        let mut plugin = Plugin {
            manifest,
            dir: dir.to_path_buf(),
            source: dir.to_path_buf(),
            table,
            handle,
            slow_warned: Cell::new(None),
            _host: host,
            ctx,
            _lib: lib,
            module,
            started: false,
        };
        plugin.ctx.has_filter.set(plugin.table.filter.is_some());
        if plugin.table.filter.is_none() {
            // Claimed in entry, but there is no filter to run: the claim would
            // block a real filter plugin for good.
            self.stop_filter_of(&plugin.manifest.id);
        }
        let r = match plugin.table.start {
            Some(f) => self.call(&plugin, "start", || unsafe { f(plugin.table.plugin_data) }),
            None => ASP_OK,
        };
        if r != ASP_OK {
            // Not started: its `stop` must not run. What it registered goes, before its
            // DLL is unloaded (its textures may reach the DLL's code when released).
            let id = plugin.manifest.id.clone();
            self.retire(&plugin);
            drop(plugin);
            bail!("{id} failed to start (code {r})");
        }
        plugin.started = true;
        log::info!("plugin {} {} loaded", plugin.manifest.id, plugin.manifest.version);
        self.not_running.retain(|p| p.id != plugin.manifest.id);
        self.loaded.push(plugin);
        self.shared.mark_views_changed();
        Ok(())
    }

    /// Calls into plugin `p` (on the main thread). Afterwards the renderer's drawing state
    /// is reset (the plugin may have drawn with it), and a call that took long is logged
    /// (the whole app, VR included, waits for it).
    fn call<R>(&self, p: &Plugin, what: &str, f: impl FnOnce() -> R) -> R {
        let t = Instant::now();
        let r = {
            let _c = crash::Calling::enter(&p.handle.id);
            f()
        };
        self.reset_device_state();
        let took = t.elapsed();
        if took >= SLOW_CALL && p.slow_warned.get().is_none_or(|w| w.elapsed() >= SLOW_WARN_EVERY) {
            p.slow_warned.set(Some(Instant::now()));
            let msg = format!("{what} took {} ms: Asprena waits for it (do slow work on a thread of your own)", took.as_millis());
            log::warn!("[plugin {}] {msg}", p.manifest.id);
            push_log(&self.shared, &p.manifest.id, msg);
        }
        r
    }

    /// Runs posted work: all of it, or only what plugin load `gen` posted.
    fn run_posted(&self, gen: Option<u64>) {
        let posted: Vec<Posted> = {
            let mut q = self.shared.posted.lock().unwrap_or_else(|e| e.into_inner());
            match gen {
                None => std::mem::take(&mut *q),
                Some(g) => {
                    let (mine, rest) = std::mem::take(&mut *q).into_iter().partition(|p| p.gen == g);
                    *q = rest;
                    mine
                }
            }
        };
        for item in posted {
            // Only for a plugin still loaded (a stopped one's posts were dropped).
            if let Some(p) = self.loaded.iter().find(|p| p.handle.gen == item.gen) {
                self.call(p, "a posted function", || unsafe { (item.f)(item.user) });
            }
        }
    }

    /// Plugins that caught and logged [`crash::PANIC_LIMIT`] panics this run (each named
    /// once): the app turns them off.
    pub fn take_failing(&self) -> Vec<(String, String)> {
        self.loaded
            .iter()
            .filter(|p| {
                let n = p.handle.panics.load(Ordering::Relaxed);
                n >= crash::PANIC_LIMIT
                    && n != u32::MAX
                    && p.handle.panics.compare_exchange(n, u32::MAX, Ordering::Relaxed, Ordering::Relaxed).is_ok()
            })
            .map(|p| (p.manifest.id.clone(), p.manifest.name.clone()))
            .collect()
    }

    /// Once per app frame: run posted work, then every plugin's `frame`.
    pub fn frame(&mut self) {
        self.run_posted(None);
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f64();
        self.last_frame = now;
        for p in &self.loaded {
            if let Some(f) = p.table.frame {
                self.call(p, "frame", || unsafe { f(p.table.plugin_data, dt) });
            }
        }
        // Changed settings reach the disk within a second.
        if now - self.last_save >= Duration::from_secs(1) {
            self.last_save = now;
            for p in &self.loaded {
                p.ctx.save_settings(false);
            }
        }
    }

    /// Changes a running plugin's setting (saved within a second). False for an unknown plugin.
    pub fn set_setting(&self, plugin: &str, key: &str, value: &str) -> bool {
        let Some(p) = self.loaded.iter().find(|p| p.manifest.id == plugin) else { return false };
        let old = p.ctx.settings.borrow_mut().insert(key.to_string(), value.to_string());
        if old.as_deref() != Some(value) {
            p.ctx.settings_dirty.set(true);
            self.shared.mark_views_changed();
        }
        true
    }

    /// The last lines a plugin logged, oldest first.
    pub fn log_of(&self, plugin: &str) -> Vec<String> {
        self.shared.logs.borrow().get(plugin).map(|l| l.iter().cloned().collect()).unwrap_or_default()
    }

    /// Every plugin screen, with CPU pixels copied into a texture on the plugin device.
    pub fn screens(&self) -> Vec<Screen> {
        let mut out = Vec::new();
        let now = Instant::now();
        for (handle, rec) in self.shared.overlays.borrow_mut().iter_mut() {
            // Inside the failure backoff the content stays dirty and nothing is
            // reported changed: the old texture stays up until the retry.
            let due = rec.upload_retry_at.is_none_or(|t| now >= t);
            let mut changed = due && std::mem::take(&mut rec.content_dirty);
            let texture = match &rec.content {
                Content::None => None,
                Content::Texture(t) => Some(t.clone()),
                Content::Pixels { width, height, data } => {
                    if changed {
                        match upload(&self.shared, &mut rec.uploaded, *width, *height, data) {
                            Ok(()) => {
                                rec.upload_failures = 0;
                                rec.upload_retry_at = None;
                            }
                            Err(e) => {
                                // Still dirty, so it is tried again instead of the
                                // old texture staying for good; after a growing
                                // wait, so a dead device is not retried (and
                                // warned about) every frame.
                                rec.content_dirty = true;
                                changed = false; // the old texture is still what shows
                                rec.upload_failures = rec.upload_failures.saturating_add(1);
                                rec.upload_retry_at = Some(now + retry_delay(rec.upload_failures, Duration::from_millis(100), Duration::from_secs(5)));
                                if rec.upload_failures == 1 {
                                    log::warn!("plugin {} screen {}: {e:#}", rec.owner, rec.key);
                                }
                            }
                        }
                    }
                    rec.uploaded.as_ref().map(|(t, _, _)| t.clone())
                }
            };
            let aspect = texture.as_ref().map_or(0.0, |t| {
                let mut d = Default::default();
                unsafe { t.GetDesc(&mut d) };
                d.Height as f32 / d.Width.max(1) as f32
            });
            out.push(Screen {
                handle: *handle,
                key: rec.key.clone(),
                name: rec.name.clone(),
                visible: rec.visible,
                placement: rec.placement,
                grabbable: rec.grabbable,
                texture,
                changed,
                aspect,
            });
        }
        out
    }

    /// Sends a pointer event on screen `o` to the plugin that owns it.
    pub fn pointer(&self, o: AspOverlay, ev: &AspPointerEvent) {
        let Some(owner) = self.shared.overlays.borrow().get(&o).map(|r| r.owner.clone()) else { return };
        if let Some(p) = self.loaded.iter().find(|p| p.manifest.id == owner) {
            if let Some(f) = p.table.pointer {
                self.call(p, "pointer", || unsafe { f(p.table.plugin_data, o, ev) });
            }
        }
    }

    /// The user may grab screen `o` and move it (visible, grabbable, placed in space).
    pub fn movable(&self, o: AspOverlay) -> bool {
        self.shared
            .overlays
            .borrow()
            .get(&o)
            .is_some_and(|r| r.visible && r.grabbable && r.placement.is_some_and(|p| p.anchor == ASP_ANCHOR_SPACE))
    }

    /// Where the user moved a grabbable screen (standing space), and its width times `scale`
    /// (kept within 0.3..2.5 m, as in next).
    pub fn move_screen(&self, o: AspOverlay, pose: &asprena_core::math::Pose, scale: f32) {
        let mut map = self.shared.overlays.borrow_mut();
        let Some(p) = map.get_mut(&o).and_then(|r| r.placement.as_mut()).filter(|p| p.anchor == ASP_ANCHOR_SPACE) else {
            return;
        };
        p.offset = pose_to_ld(pose);
        if !p.width_m.is_finite() {
            p.width_m = 1.0;
        }
        // A NaN scale would make width_m NaN for good (clamp keeps NaN).
        if scale.is_finite() && scale != 1.0 {
            let w = p.width_m * scale;
            if w.is_finite() {
                p.width_m = w.clamp(0.3, 2.5);
            }
        }
    }

    /// Asks the layout plugin (the first loaded one that declares `layout = true` and has a
    /// layout function) for final poses. None when there is none.
    pub fn layout(&self, requests: &[AspLayoutRequest]) -> Option<Vec<AspPose>> {
        let p = self.loaded.iter().find(|p| p.manifest.layout && p.table.layout.is_some())?;
        let mut out: Vec<AspPose> = requests.iter().map(|r| r.resolved).collect();
        let f = p.table.layout?;
        self.call(p, "layout", || unsafe { f(p.table.plugin_data, requests.as_ptr(), requests.len(), out.as_mut_ptr()) });
        // A pose the layout plugin ruined (NaN, zero quaternion) falls back to the
        // resolved one, as the deck would do with it anyway.
        for (o, r) in out.iter_mut().zip(requests) {
            if pose_from_ld(o).is_none() {
                *o = r.resolved;
            }
        }
        Some(out)
    }

    /// This frame's VR state for `vr_get_pose` / `vr_get_battery` (None: not known).
    pub fn set_vr(&self, poses: [Option<asprena_core::math::Pose>; 3], battery: [Option<f32>; 2]) {
        self.shared.poses.set(poses);
        self.shared.battery.set(battery);
    }

    /// Fills in (or, with None, takes back) a reserved setting `host.<name>`.
    pub fn set_host_value(&self, name: &str, value: Option<String>) {
        let key = format!("host.{name}");
        self.set_host_str(&key, value.as_deref());
    }

    /// Fills in (or, with None, takes back) a reserved setting by full key (`host.<name>`),
    /// reusing the stored `String` so unchanged values allocate nothing.
    pub fn set_host_str(&self, key: &str, value: Option<&str>) {
        let mut m = self.shared.host_values.borrow_mut();
        match value {
            Some(v) => {
                if let Some(cur) = m.get_mut(key) {
                    if cur != v {
                        cur.clear();
                        cur.push_str(v);
                    }
                } else {
                    m.insert(key.to_string(), v.to_string());
                }
            }
            None => {
                m.remove(key);
            }
        }
    }

    /// Formats `pose` as [`pose_text`] into `key` (`host.<name>`), reusing internal buffers.
    pub fn set_host_pose(&self, key: &str, pose: Option<&asprena_core::math::Pose>) {
        use std::fmt::Write;
        let Some(p) = pose else {
            self.shared.host_values.borrow_mut().remove(key);
            return;
        };
        let mut scratch = self.shared.pose_scratch.borrow_mut();
        scratch.clear();
        let (v, q) = (p.position, p.rotation);
        let _ = write!(scratch, "{} {} {} {} {} {} {}", v.x, v.y, v.z, q.x, q.y, q.z, q.w);
        self.set_host_str(key, Some(scratch.as_str()));
    }

    /// Registered actions: (plugin id, action id, display name, default binding).
    pub fn action_list(&self) -> Vec<(String, String, String, String)> {
        self.shared.actions.borrow().values().cloned().collect()
    }

    /// Changes whenever [`Self::action_list`] may have changed.
    pub fn actions_changed(&self) -> u64 {
        self.shared.actions_changed.get()
    }

    /// GPU textures held for plugin overlays and panel filters (for `ASPRENA_PROFILE=1`).
    pub fn gpu_usage(&self) -> (usize, u64) {
        let (mut count, mut bytes) = self.shared.filter.gpu_usage();
        for rec in self.shared.overlays.borrow().values() {
            if let Some((_, w, h)) = &rec.uploaded {
                count += 1;
                bytes += u64::from(*w) * u64::from(*h) * 4;
            }
            if let Content::Texture(t) = &rec.content {
                count += 1;
                bytes += crate::render::d3d11::texture_bytes(t);
            }
        }
        (count, bytes)
    }

    /// Changes whenever [`Self::views`] may have changed.
    pub fn views_changed(&self) -> u64 {
        self.shared.views_changed.get()
    }

    /// A binding of action `action` of `plugin` went down or up: tells the plugin.
    pub fn fire_action(&self, plugin: &str, action: &str, down: bool) {
        let handle = self.shared.actions.borrow().iter().find(|(_, a)| a.0 == plugin && a.1 == action).map(|(h, _)| *h);
        let Some(handle) = handle else { return };
        if let Some(p) = self.loaded.iter().find(|p| p.manifest.id == plugin) {
            if let Some(f) = p.table.action {
                self.call(p, "action", || unsafe { f(p.table.plugin_data, handle, down as i32) });
            }
        }
    }

    /// Registered actions: (plugin id, action id), in registration order.
    pub fn shared_actions(&self) -> Vec<(String, String)> {
        self.shared.actions.borrow().values().map(|a| (a.0.clone(), a.1.clone())).collect()
    }

    /// Admin mode, before its approval is revoked: stops the plugin (its DLL is in the
    /// approved copy, which is about to be deleted) and shows it as not approved.
    pub fn stop_for_revoke(&mut self, plugin: &str) {
        self.revocable.borrow_mut().clear();
        if let Some(i) = self.loaded.iter().position(|p| p.manifest.id == plugin) {
            let (m, dir) = (self.loaded[i].manifest.clone(), self.loaded[i].source.clone());
            self.unload(i);
            self.not_running.push(NotRunning { id: plugin.to_string(), name: m.name.clone(), dir, error: None, manifest: Some(m), unapproved: Some(false) });
        } else if let Some(n) = self.not_running.iter_mut().find(|p| p.id == plugin) {
            n.unapproved = Some(false);
        }
        self.shared.mark_views_changed();
    }

    /// Stops a plugin (the caller remembers that it is off) or loads it again.
    pub fn set_enabled(&mut self, plugin: &str, on: bool) -> Result<()> {
        if self.set_hosted_enabled(plugin, on) {
            return Ok(());
        }
        if on {
            let i = self.not_running.iter().position(|p| p.id == plugin).ok_or_else(|| anyhow!("{plugin} is not off"))?;
            let source = self.not_running[i].dir.clone();
            let dir = match self.load_dir_for(&source, plugin) {
                Ok(d) => d,
                Err(changed) => {
                    self.not_running[i].unapproved = Some(changed);
                    self.not_running[i].error = None;
                    self.shared.mark_views_changed();
                    bail!("{plugin} is not approved");
                }
            };
            if let Err(e) = self.load(&dir) {
                if let Some(n) = self.not_running.iter_mut().find(|p| p.id == plugin) {
                    n.error = Some(format!("{e:#}"));
                    n.unapproved = None;
                    self.shared.mark_views_changed();
                }
                return Err(e);
            }
            self.set_source(plugin, &source);
            log::info!("plugin {plugin} turned on");
        } else {
            let Some(i) = self.loaded.iter().position(|p| p.manifest.id == plugin) else {
                // On but not running (not approved, or it failed to load): nothing to
                // stop, but it is off now, so the page must not keep showing it as on
                // (views() reads error/unapproved as enabled). Turning it on again
                // re-runs the approval check above, so clearing them weakens nothing.
                if let Some(n) = self.not_running.iter_mut().find(|p| p.id == plugin) {
                    n.error = None;
                    n.unapproved = None;
                    self.shared.mark_views_changed();
                    log::info!("plugin {plugin} turned off (it was not running)");
                    return Ok(());
                }
                bail!("no plugin {plugin}");
            };
            let (m, dir) = (self.loaded[i].manifest.clone(), self.loaded[i].source.clone());
            self.unload(i);
            self.not_running.push(NotRunning { id: plugin.to_string(), name: m.name.clone(), dir, error: None, manifest: Some(m), unapproved: None });
            self.shared.mark_views_changed();
            log::info!("plugin {plugin} turned off");
        }
        Ok(())
    }

    /// Stops every plugin and looks for them again (plugins added, removed or changed).
    pub fn reload_all(&mut self, dirs: &[PathBuf], disabled: &[String]) {
        self.revocable.borrow_mut().clear();
        while !self.loaded.is_empty() {
            self.unload(self.loaded.len() - 1);
        }
        self.not_running.clear();
        self.shared.mark_views_changed();
        self.load_dirs(dirs, disabled);
    }

    /// Stops a plugin and loads it again (to pick up changed settings). The
    /// folder goes through the same approval check as a first load
    /// (`load_dir_for`): what is on disk now may not be what was approved
    /// when it first loaded, and reloading must not run it unapproved.
    pub fn reload(&mut self, plugin: &str) -> Result<()> {
        self.revocable.borrow_mut().clear();
        if self.restart_hosted(plugin) {
            return Ok(());
        }
        let i = self.loaded.iter().position(|p| p.manifest.id == plugin).ok_or_else(|| anyhow!("no plugin {plugin}"))?;
        let (m, source) = (self.loaded[i].manifest.clone(), self.loaded[i].source.clone());
        self.unload(i);
        let dir = match self.load_dir_for(&source, plugin) {
            Ok(d) => d,
            Err(changed) => {
                // Still listed, as not approved (changed), like a first load
                // that was refused: approving it turns it on again.
                log::warn!("plugin {plugin}: not approved{}; not reloaded", if changed { " (changed)" } else { "" });
                self.not_running.push(NotRunning {
                    id: plugin.to_string(),
                    name: m.name.clone(),
                    dir: source,
                    error: None,
                    manifest: Some(m),
                    unapproved: Some(changed),
                });
                self.shared.mark_views_changed();
                bail!("{plugin} is not approved");
            }
        };
        if let Err(e) = self.load(&dir) {
            // Still listed, with what went wrong.
            let error = Some(format!("{e:#}"));
            self.not_running.push(NotRunning { id: plugin.to_string(), name: m.name.clone(), dir: source, error, manifest: Some(m), unapproved: None });
            self.shared.mark_views_changed();
            return Err(e);
        }
        self.set_source(plugin, &source);
        log::info!("plugin {plugin} reloaded");
        Ok(())
    }

    /// Stops the plugin at `i` and removes what it left. In this order: what it posted
    /// before stopping runs (its last results), it stops, what it posted while stopping is
    /// dropped and later host calls are refused, its screens, panels and filter go, and
    /// last its DLL is unloaded (releasing its textures may reach the DLL's code).
    fn unload(&mut self, i: usize) {
        self.run_posted(Some(self.loaded[i].handle.gen));
        let mut p = self.loaded.remove(i);
        if p.started {
            if let Some(f) = p.table.stop {
                self.call(&p, "stop", || unsafe { f(p.table.plugin_data) });
            }
            p.started = false;
        }
        self.retire(&p);
        drop(p);
        self.shared.mark_views_changed();
    }

    /// A plugin stopped (or never started): refuse its later host calls and posts, and
    /// remove what it registered. Its DLL is still loaded.
    fn retire(&self, p: &Plugin) {
        p.handle.retire();
        self.forget(&p.manifest.id);
        self.reset_device_state();
    }

    /// Removes what a plugin registered (after it stopped, or when its entry
    /// failed after registering things: then no Plugin is ever built, so this is
    /// the only cleanup its hosted plugins and keyboard request get).
    fn forget(&self, id: &str) {
        self.shared.actions.borrow_mut().retain(|_, a| a.0 != id);
        self.shared.actions_changed.set(self.shared.actions_changed.get().wrapping_add(1));
        // Its screens go with it (textures may come from the DLL's own code).
        self.shared.overlays.borrow_mut().retain(|_, r| r.owner != id);
        self.close_panels_of(id);
        self.stop_filter_of(id);
        // What it ran goes with it (Plugin::drop does this too; a no-op then).
        let mut hosted = self.shared.hosted.borrow_mut();
        let before = hosted.len();
        hosted.retain(|x| x.parent != id);
        if hosted.len() != before {
            self.shared.mark_views_changed();
        }
        drop(hosted);
        // A keyboard request it left pending is withdrawn. One already taken by
        // the app is put away by Plugin::drop's keyboard-off on the unload path;
        // on the entry-failure path none can have been taken yet (entry runs on
        // this thread).
        self.shared.keyboard.borrow_mut().retain(|(owner, _)| owner != id);
    }
}

impl Drop for Plugins {
    fn drop(&mut self) {
        // Stop in reverse load order. Asprena is exiting: each plugin is stopped and what
        // it registered goes, but its DLL stays loaded (12-17 a thread a plugin left running
        // crashed in its unloaded DLL as Asprena closed).
        for p in &mut self.loaded {
            p._lib.keep_loaded();
        }
        while !self.loaded.is_empty() {
            self.unload(self.loaded.len() - 1);
        }
    }
}

pub fn pose_to_ld(p: &asprena_core::math::Pose) -> AspPose {
    AspPose {
        position: AspVec3 { x: p.position.x, y: p.position.y, z: p.position.z },
        rotation: AspQuat { x: p.rotation.x, y: p.rotation.y, z: p.rotation.z, w: p.rotation.w },
    }
}

/// A pose as the reserved settings give it: "x y z qx qy qz qw".
pub fn pose_text(p: &asprena_core::math::Pose) -> String {
    let (v, q) = (p.position, p.rotation);
    format!("{} {} {} {} {} {} {}", v.x, v.y, v.z, q.x, q.y, q.z, q.w)
}

/// None for NaN or a zero quaternion.
pub fn pose_from_ld(p: &AspPose) -> Option<asprena_core::math::Pose> {
    let pos = glam::Vec3::new(p.position.x, p.position.y, p.position.z);
    let q = glam::Quat::from_xyzw(p.rotation.x, p.rotation.y, p.rotation.z, p.rotation.w);
    (pos.is_finite() && q.is_finite() && q.length() > 1e-6).then(|| asprena_core::math::Pose::new(pos, q.normalize()))
}

// ---- host functions -------------------------------------------------------------

unsafe fn handle<'a>(h: HostData) -> &'a Handle {
    &*(h as *const Handle)
}

/// The plugin's Ctx, for a host function called on the main thread while the plugin is
/// loaded. None otherwise (the caller answers ASP_ERR_INVALID, 0 or nothing): the state
/// behind it is single-threaded, and from another thread it would be corrupted silently.
unsafe fn ctx<'a>(h: HostData) -> Option<&'a Ctx> {
    if h.is_null() {
        return None;
    }
    let hd = handle(h);
    if std::thread::current().id() != hd.main {
        if !hd.warned.swap(true, Ordering::Relaxed) {
            log::warn!("[plugin {}] called the host from another thread (only post, time_seconds and log may be); refused", hd.id);
        }
        return None;
    }
    let c = hd.ctx.load(Ordering::Acquire);
    (!c.is_null()).then(|| &*c)
}

/// `ctx` without the wrong-thread warning, for `log`: logging from a plugin thread
/// is allowed, so it must neither warn nor spend the one warning a real violation
/// gets.
unsafe fn ctx_quiet<'a>(h: HostData) -> Option<&'a Ctx> {
    if h.is_null() {
        return None;
    }
    let hd = handle(h);
    if std::thread::current().id() != hd.main {
        return None;
    }
    let c = hd.ctx.load(Ordering::Acquire);
    (!c.is_null()).then(|| &*c)
}

/// A plugin string read with a cap: longer than `max` bytes is cut and marked, so a
/// huge `len` cannot make the host keep megabytes for a log line or a setting.
pub(super) unsafe fn asp_trunc(s: AspStr, max: usize) -> String {
    if s.ptr.is_null() || s.len > AspStr::MAX_LEN {
        return String::new(); // what to_string reads such a string as, unmarked
    }
    if s.len <= max {
        return s.to_string();
    }
    // Cut on a character boundary: cutting at `max` bytes through a multibyte
    // character would leave a U+FFFD at the end of otherwise good text.
    let mut t = {
        let bytes = std::slice::from_raw_parts(s.ptr, max);
        let cut = match std::str::from_utf8(bytes) {
            Ok(_) => max,
            // An unfinished character at the end: leave it out whole. Invalid
            // bytes earlier keep the lossy reading to_string would give.
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(_) => max,
        };
        String::from_utf8_lossy(&bytes[..cut]).into_owned()
    };
    t.push_str("... [truncated]");
    t
}

/// Adds a line to a plugin's log (the settings page shows the last lines).
fn push_log(shared: &Shared, id: &str, msg: String) {
    let mut logs = shared.logs.borrow_mut();
    let lines = logs.entry(id.to_string()).or_default();
    if lines.len() >= LOG_LINES {
        lines.pop_front();
    }
    lines.push_back(msg);
    shared.mark_views_changed();
}

unsafe extern "C" fn host_log(h: HostData, level: AspLogLevel, msg: AspStr) {
    if h.is_null() {
        return;
    }
    let lvl = match level {
        1 => log::Level::Error,
        2 => log::Level::Warn,
        4 => log::Level::Debug,
        _ => log::Level::Info,
    };
    let msg = asp_trunc(msg, 8192);
    let hd = handle(h);
    if level == 1 && msg.starts_with("panic in ") {
        // Stops short of u32::MAX ("already reported"), in one atomic step: a
        // check-then-add could race take_failing storing u32::MAX and wrap it to 0.
        let _ = hd.panics.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n < u32::MAX - 1).then(|| n + 1));
    }
    match ctx_quiet(h) {
        Some(c) => {
            log::log!(lvl, "[plugin {}] {}", c.manifest.id, msg);
            push_log(&c.shared, &c.manifest.id, msg);
        }
        // From a plugin thread (or after it stopped): the app's log only, which is
        // thread-safe.
        None => log::log!(lvl, "[plugin {}] {}", hd.id, msg),
    }
}

/// Any thread. Refused once the plugin has stopped; touches nothing freed then.
unsafe extern "C" fn host_post(h: HostData, f: Option<unsafe extern "C" fn(*mut c_void)>, user: *mut c_void) -> AspResult {
    let Some(f) = f else { return ASP_ERR_INVALID };
    if h.is_null() {
        return ASP_ERR_INVALID;
    }
    let hd = handle(h);
    let mut q = hd.posted.lock().unwrap_or_else(|e| e.into_inner());
    if !hd.alive.load(Ordering::Acquire) {
        return ASP_ERR_UNAVAILABLE;
    }
    q.push(Posted { f, user, gen: hd.gen });
    ASP_OK
}

/// Any thread.
unsafe extern "C" fn host_time_seconds(h: HostData) -> f64 {
    if h.is_null() {
        return 0.0;
    }
    handle(h).start.elapsed().as_secs_f64()
}

unsafe extern "C" fn host_setting_get(h: HostData, name: AspStr, out: *mut u8, len: *mut usize) -> AspResult {
    if len.is_null() {
        return ASP_ERR_INVALID;
    }
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    if name.len > 1024 {
        return ASP_ERR_INVALID;
    }
    let name = name.to_string();
    // Reserved: the app's own values (where the user faces, ...). One it has not filled in
    // is UNAVAILABLE.
    let host = c.shared.host_values.borrow();
    let settings = c.settings.borrow();
    let v = if name.starts_with("host.") {
        match host.get(&name) {
            Some(v) => v,
            None => return ASP_ERR_UNAVAILABLE,
        }
    } else {
        match settings.get(&name) {
            Some(v) => v,
            None => return ASP_ERR_NOT_FOUND,
        }
    };
    let need = v.len();
    if out.is_null() || *len < need {
        *len = need;
        return ASP_ERR_TOO_SMALL;
    }
    std::ptr::copy_nonoverlapping(v.as_ptr(), out, need);
    *len = need;
    ASP_OK
}

unsafe extern "C" fn host_setting_set(h: HostData, name: AspStr, value: AspStr) -> AspResult {
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    if name.len == 0 || name.len > 1024 || value.len > 65536 {
        return ASP_ERR_INVALID;
    }
    let name = name.to_string();
    if name.is_empty() {
        // A NULL pointer (or an over-long len) reads as "" however large len is.
        return ASP_ERR_INVALID;
    }
    // A cap on keys too: settings are written to a file, and a plugin minting keys
    // forever would grow it without bound. Updating a kept key always works.
    if c.settings.borrow().len() >= 4096 && !c.settings.borrow().contains_key(&name) {
        return ASP_ERR_INVALID;
    }
    let value = value.to_string();
    if c.settings.borrow().get(&name) != Some(&value) {
        c.settings.borrow_mut().insert(name, value);
        c.settings_dirty.set(true);
        c.shared.mark_views_changed();
    }
    ASP_OK
}

unsafe extern "C" fn host_action_register(h: HostData, id: AspStr, name: AspStr, binding: AspStr) -> AspAction {
    let Some(c) = ctx(h) else { return 0 };
    if id.len > 256 || name.len > 256 || binding.len > 256 {
        return 0;
    }
    let id = id.to_string();
    if id.is_empty() {
        return 0;
    }
    // Registering the same (plugin, action) again replaces the earlier
    // registration (later wins, same handle): a duplicate entry would
    // show twice in the settings and fire twice for one press.
    let mut actions = c.shared.actions.borrow_mut();
    if let Some((handle, entry)) = actions.iter_mut().find(|(_, a)| a.0 == c.manifest.id && a.1 == id) {
        let handle = *handle;
        *entry = (c.manifest.id.clone(), id, name.to_string(), binding.to_string());
        drop(actions);
        c.shared.actions_changed.set(c.shared.actions_changed.get().wrapping_add(1));
        return handle;
    }
    // A cap per plugin, and handles never wrap into another registration's.
    if actions.values().filter(|a| a.0 == c.manifest.id).count() >= 1024 {
        return 0;
    }
    let handle = c.shared.next_action.get();
    let Some(next) = handle.checked_add(1) else { return 0 };
    if handle == 0 {
        return 0;
    }
    c.shared.next_action.set(next);
    actions.insert(handle, (c.manifest.id.clone(), id, name.to_string(), binding.to_string()));
    drop(actions);
    c.shared.actions_changed.set(c.shared.actions_changed.get().wrapping_add(1));
    handle
}

// ---- screens (records here; deck.rs shows them) ----

/// Runs `f` on overlay `o` if this plugin owns it.
unsafe fn with_overlay(h: HostData, o: AspOverlay, f: impl FnOnce(&mut OverlayRec) -> AspResult) -> AspResult {
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    let mut map = c.shared.overlays.borrow_mut();
    match map.get_mut(&o) {
        Some(rec) if rec.owner == c.manifest.id => f(rec),
        _ => ASP_ERR_NOT_FOUND,
    }
}

unsafe extern "C" fn host_overlay_create(h: HostData, key: AspStr, name: AspStr) -> AspOverlay {
    let Some(c) = ctx(h) else { return 0 };
    if key.len > 128 || name.len > 256 {
        return 0;
    }
    let key = key.to_string();
    if key.is_empty() || !key.chars().all(|ch| ch.is_ascii_alphanumeric() || "._-".contains(ch)) {
        log::warn!("[plugin {}] overlay key must use a-z, 0-9, '.', '_' or '-': {key:?}", c.manifest.id);
        return 0;
    }
    let full = format!("{}.{key}", c.manifest.id);
    let mut map = c.shared.overlays.borrow_mut();
    if map.values().any(|r| r.key == full) {
        log::warn!("[plugin {}] overlay {key:?} already exists", c.manifest.id);
        return 0;
    }
    if map.values().filter(|r| r.owner == c.manifest.id).count() >= 256 {
        return 0;
    }
    let handle = c.shared.next_overlay.get();
    let Some(next) = handle.checked_add(1) else { return 0 };
    if handle == 0 {
        return 0;
    }
    c.shared.next_overlay.set(next);
    map.insert(
        handle,
        OverlayRec {
            owner: c.manifest.id.clone(),
            key: full,
            name: name.to_string(),
            content: Content::None,
            content_dirty: false,
            upload_failures: 0,
            upload_retry_at: None,
            visible: false,
            placement: None,
            grabbable: false,
            uploaded: None,
        },
    );
    handle
}

unsafe extern "C" fn host_overlay_destroy(h: HostData, o: AspOverlay) {
    let Some(c) = ctx(h) else { return };
    let mut map = c.shared.overlays.borrow_mut();
    if map.get(&o).is_some_and(|r| r.owner == c.manifest.id) {
        map.remove(&o);
    }
}

unsafe extern "C" fn host_overlay_set_pixels(h: HostData, o: AspOverlay, rgba: *const u8, w: u32, ht: u32, stride: u32) -> AspResult {
    if rgba.is_null() || w == 0 || ht == 0 || w > 8192 || ht > 8192 || (stride as u64) < w as u64 * 4 {
        return ASP_ERR_INVALID;
    }
    with_overlay(h, o, |rec| {
        let row = w as usize * 4;
        let mut data = Vec::with_capacity(row * ht as usize);
        for y in 0..ht as usize {
            data.extend_from_slice(std::slice::from_raw_parts(rgba.add(y * stride as usize), row));
        }
        rec.content = Content::Pixels { width: w, height: ht, data };
        rec.content_dirty = true;
        // The failure backoff stands: redrawing does not make a dead device
        // worth retrying (or warning about) every frame.
        ASP_OK
    })
}

/// The device is borrowed: valid while the app runs, no reference is added.
unsafe extern "C" fn host_overlay_get_d3d11_device(h: HostData) -> *mut c_void {
    let Some(c) = ctx(h) else { return std::ptr::null_mut() };
    match plugin_device(&c.shared) {
        Some((dev, _)) => dev.as_raw(),
        None => std::ptr::null_mut(),
    }
}

fn plugin_device(s: &Shared) -> Option<(ID3D11Device, ID3D11DeviceContext)> {
    let mut d = s.device.borrow_mut();
    if d.is_none() {
        match create_device() {
            Ok(v) => *d = Some(v),
            Err(e) => {
                log::error!("creating the D3D11 device for plugins: {e:#}");
                return None;
            }
        }
    }
    d.clone()
}

fn create_device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION};
    let mut dev = None;
    let mut ctx = None;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )?;
    }
    Ok((dev.context("no device")?, ctx.context("no device context")?))
}

/// Copies CPU pixels into the screen's texture (created or resized as needed).
fn upload(s: &Shared, slot: &mut Option<(ID3D11Texture2D, u32, u32)>, w: u32, h: u32, data: &[u8]) -> Result<()> {
    use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT};
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
    let (dev, ctx) = plugin_device(s).context("no D3D11 device")?;
    if !slot.as_ref().is_some_and(|(_, tw, th)| (*tw, *th) == (w, h)) {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let mut tex = None;
        unsafe { dev.CreateTexture2D(&desc, None, Some(&mut tex))? };
        *slot = Some((tex.context("CreateTexture2D returned nothing")?, w, h));
    }
    let tex = &slot.as_ref().unwrap().0;
    unsafe { ctx.UpdateSubresource(tex, 0, None, data.as_ptr() as *const _, w * 4, 0) };
    Ok(())
}

unsafe extern "C" fn host_overlay_set_d3d11_texture(h: HostData, o: AspOverlay, tex: *mut c_void) -> AspResult {
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    // Ask the object itself (a view or a DXGI surface passed by mistake would otherwise
    // be called through the wrong table), and take only a plain 2D texture made on the
    // device this host gave out.
    let Some(any) = windows::core::IUnknown::from_raw_borrowed(&tex) else { return ASP_ERR_INVALID };
    let Ok(t) = any.cast::<ID3D11Texture2D>() else { return ASP_ERR_INVALID };
    let Some((dev, _)) = plugin_device(&c.shared) else { return ASP_ERR_UNAVAILABLE };
    if !t.GetDevice().is_ok_and(|d| d == dev) {
        log::warn!("[plugin {}] overlay_set_d3d11_texture: the texture is not on the host's device", c.manifest.id);
        return ASP_ERR_INVALID;
    }
    let mut d = Default::default();
    t.GetDesc(&mut d);
    use windows::Win32::Graphics::Direct3D11::D3D11_BIND_SHADER_RESOURCE;
    if d.SampleDesc.Count != 1
        || d.BindFlags & D3D11_BIND_SHADER_RESOURCE.0 as u32 == 0
        || !(1..=8192).contains(&d.Width)
        || !(1..=8192).contains(&d.Height)
    {
        log::warn!("[plugin {}] overlay_set_d3d11_texture: needs one sample, a shader resource, 1..8192 pixels a side", c.manifest.id);
        return ASP_ERR_INVALID;
    }
    with_overlay(h, o, |rec| {
        rec.content = Content::Texture(t);
        rec.content_dirty = true;
        rec.upload_failures = 0;
        rec.upload_retry_at = None;
        rec.uploaded = None;
        ASP_OK
    })
}

unsafe extern "C" fn host_overlay_show(h: HostData, o: AspOverlay, visible: i32) -> AspResult {
    with_overlay(h, o, |rec| {
        rec.visible = visible != 0;
        ASP_OK
    })
}

unsafe extern "C" fn host_overlay_request_placement(h: HostData, o: AspOverlay, p: *const AspPlacement) -> AspResult {
    if p.is_null() {
        return ASP_ERR_INVALID;
    }
    let p = *p;
    // A NaN/inf offset or a zero quaternion is refused here, where the plugin can
    // hear about it, instead of being stored and silently never shown. Which
    // overlay it anchors to is not checked: the deck resolves chains, and an
    // anchor that does not exist (yet) simply does not show.
    if !(0..=4).contains(&p.anchor) || !(p.width_m > 0.0 && p.width_m < 100.0) || pose_from_ld(&p.offset).is_none() {
        return ASP_ERR_INVALID;
    }
    with_overlay(h, o, |rec| {
        rec.placement = Some(p);
        ASP_OK
    })
}

unsafe extern "C" fn host_overlay_set_grabbable(h: HostData, o: AspOverlay, grabbable: i32) -> AspResult {
    with_overlay(h, o, |rec| {
        rec.grabbable = grabbable != 0;
        ASP_OK
    })
}

unsafe extern "C" fn host_overlay_get_placement(h: HostData, o: AspOverlay, out: *mut AspPlacement) -> AspResult {
    if out.is_null() {
        return ASP_ERR_INVALID;
    }
    with_overlay(h, o, |rec| match rec.placement {
        Some(p) => {
            *out = p;
            ASP_OK
        }
        None => ASP_ERR_UNAVAILABLE,
    })
}

// ---- VR state ----

unsafe extern "C" fn host_vr_get_pose(h: HostData, which: AspAnchor, out: *mut AspPose) -> AspResult {
    if out.is_null() || !(0..=3).contains(&which) {
        return ASP_ERR_INVALID;
    }
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    if which == ASP_ANCHOR_SPACE {
        *out = pose_to_ld(&asprena_core::math::Pose::default());
        return ASP_OK;
    }
    match c.shared.poses.get()[(which - 1) as usize] {
        Some(p) => {
            *out = pose_to_ld(&p);
            ASP_OK
        }
        None => ASP_ERR_UNAVAILABLE,
    }
}

unsafe extern "C" fn host_vr_get_battery(h: HostData, hand: AspHand, out: *mut f32) -> AspResult {
    if out.is_null() || !(0..=1).contains(&hand) {
        return ASP_ERR_INVALID;
    }
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    match c.shared.battery.get()[hand as usize] {
        Some(v) => {
            *out = v;
            ASP_OK
        }
        None => ASP_ERR_UNAVAILABLE,
    }
}

// ---- not wired to the app yet ----
unsafe extern "C" fn host_settings_open(h: HostData) -> AspResult {
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    c.shared.settings_requested.set(true);
    ASP_OK
}

/// Keys a plugin sends; the app sends them (and brings the VR game to the front first
/// when the panels are hidden, as next did).
#[derive(Clone, Debug, PartialEq)]
pub enum KeyRequest {
    Text(String),
    /// Windows virtual-key code.
    Key { vk: u16, down: bool },
    /// Set-1 scan code, as a hardware keyboard (the layout and IME apply).
    Scan { scan: u16, extended: bool, down: bool },
}

impl Plugins {
    pub fn take_key_requests(&self) -> Vec<KeyRequest> {
        std::mem::take(&mut *self.shared.keys.borrow_mut())
    }

    /// Plugins asking to show (true) or put away (false) the keyboard, in order.
    pub fn take_keyboard_requests(&self) -> Vec<(String, bool)> {
        std::mem::take(&mut *self.shared.keyboard.borrow_mut())
    }
}

/// Sending input needs `input_send = true` in plugin.toml.
unsafe fn send(h: HostData, r: KeyRequest) -> AspResult {
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    if !c.manifest.input_send {
        return ASP_ERR_DENIED;
    }
    c.shared.keys.borrow_mut().push(r);
    ASP_OK
}
unsafe extern "C" fn host_input_send_text(h: HostData, text: AspStr) -> AspResult {
    if text.len > 4096 {
        return ASP_ERR_INVALID;
    }
    send(h, KeyRequest::Text(text.to_string()))
}
unsafe extern "C" fn host_input_send_key(h: HostData, vk: u32, down: i32) -> AspResult {
    if !(1..=254).contains(&vk) {
        return ASP_ERR_INVALID;
    }
    send(h, KeyRequest::Key { vk: vk as u16, down: down != 0 })
}
unsafe extern "C" fn host_input_send_scan(h: HostData, scan: u32, extended: i32, down: i32) -> AspResult {
    if !(1..=0x7F).contains(&scan) {
        return ASP_ERR_INVALID;
    }
    send(h, KeyRequest::Scan { scan: scan as u16, extended: extended != 0, down: down != 0 })
}

unsafe extern "C" fn host_keyboard_show(h: HostData, show: i32) -> AspResult {
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    c.shared.keyboard.borrow_mut().push((c.manifest.id.clone(), show != 0));
    ASP_OK
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A host_data for `c` (the handle is leaked, as in the app).
    pub(super) fn test_h(c: &Ctx) -> HostData {
        Handle::new(c, &c.manifest.id, &c.shared).as_host_data()
    }

    pub(super) fn test_ctx(ps: &Plugins) -> Ctx {
        Ctx {
            manifest: Manifest::parse("id = 't'\nname = 'T'\nversion = '1'\nabi = 1\ndll = 't.dll'\n").unwrap(),
            dir: std::env::temp_dir(),
            shared: ps.shared.clone(),
            settings: RefCell::new(BTreeMap::new()),
            settings_dirty: Cell::new(false),
            save_failures: Cell::new(0),
            save_retry_at: Cell::new(None),
            note_window: Cell::new((Instant::now(), 0)),
            has_filter: Cell::new(true),
        }
    }

    unsafe extern "C" fn nop(_: *mut c_void) {}

    #[test]
    fn turning_off_a_plugin_that_does_not_run_is_fine() {
        let mut ps = Plugins::new(None);
        ps.not_running.push(NotRunning {
            id: "x".into(),
            name: "X".into(),
            dir: PathBuf::new(),
            error: Some("not approved".into()),
            manifest: None,
            unapproved: Some(true),
        });
        assert!(ps.set_enabled("x", false).is_ok());
        assert!(ps.set_enabled("nobody", false).is_err());
        // Off means off on the page too, not still "on" from its old error.
        let v = ps.views();
        assert_eq!(v.len(), 1);
        assert!(!v[0].enabled && v[0].error.is_none() && v[0].unapproved.is_none());
    }

    #[test]
    fn post_refused_after_stop() {
        let ps = Plugins::new(None);
        let c = test_ctx(&ps);
        let a = Handle::new(&c, "a", &c.shared);
        let b = Handle::new(&c, "b", &c.shared);
        unsafe {
            assert_eq!(host_post(a.as_host_data(), Some(nop), std::ptr::null_mut()), ASP_OK);
            assert_eq!(host_post(b.as_host_data(), Some(nop), std::ptr::null_mut()), ASP_OK);
        }
        a.retire();
        // a's queued call is gone, b's stays; a can post no more and reaches no Ctx.
        let q: Vec<u64> = c.shared.posted.lock().unwrap().iter().map(|p| p.gen).collect();
        assert_eq!(q, vec![b.gen]);
        unsafe {
            assert_eq!(host_post(a.as_host_data(), Some(nop), std::ptr::null_mut()), ASP_ERR_UNAVAILABLE);
            assert!(ctx(a.as_host_data()).is_none());
            assert!(host_time_seconds(a.as_host_data()) >= 0.0);
        }
    }

    #[test]
    fn panic_counter_never_wraps_past_reported() {
        let ps = Plugins::new(None);
        let c = test_ctx(&ps);
        let hd = Handle::new(&c, "t", &c.shared);
        let h = hd.as_host_data();
        let msg = "panic in x";
        let s = AspStr { ptr: msg.as_ptr(), len: msg.len() };
        hd.panics.store(u32::MAX, Ordering::Relaxed);
        unsafe { host_log(h, 1, s) };
        assert_eq!(hd.panics.load(Ordering::Relaxed), u32::MAX, "reported stays reported");
        hd.panics.store(u32::MAX - 2, Ordering::Relaxed);
        unsafe { host_log(h, 1, s) };
        assert_eq!(hd.panics.load(Ordering::Relaxed), u32::MAX - 1);
        unsafe { host_log(h, 1, s) };
        assert_eq!(hd.panics.load(Ordering::Relaxed), u32::MAX - 1, "stops short of the sentinel");
    }

    #[test]
    fn other_thread_refused() {
        let ps = Plugins::new(None);
        let c = test_ctx(&ps);
        let h = test_h(&c) as usize;
        let (set, post) = std::thread::spawn(move || unsafe {
            let h = h as HostData;
            let v = "x";
            let set = host_setting_set(h, AspStr { ptr: v.as_ptr(), len: 1 }, AspStr { ptr: v.as_ptr(), len: 1 });
            (set, host_post(h, Some(nop), std::ptr::null_mut()))
        })
        .join()
        .unwrap();
        assert_eq!(set, ASP_ERR_INVALID);
        assert_eq!(post, ASP_OK);
        assert!(c.settings.borrow().is_empty());
    }

    fn get(h: HostData, name: &str) -> (AspResult, String) {
        let mut buf = [0u8; 256];
        let mut len = buf.len();
        let r = unsafe { host_setting_get(h, AspStr { ptr: name.as_ptr(), len: name.len() }, buf.as_mut_ptr(), &mut len) };
        (r, String::from_utf8_lossy(&buf[..if r == ASP_OK { len } else { 0 }]).into_owned())
    }

    #[test]
    fn vr_state_and_reserved_settings() {
        let ps = Plugins::new(None);
        let c = test_ctx(&ps);
        let h = test_h(&c);
        let mut out = AspPose::default();
        let mut f = 0.0f32;
        unsafe {
            assert_eq!(host_vr_get_pose(h, ASP_ANCHOR_HEAD, &mut out), ASP_ERR_UNAVAILABLE);
            assert_eq!(host_vr_get_pose(h, 7, &mut out), ASP_ERR_INVALID);
            assert_eq!(host_vr_get_battery(h, 0, &mut f), ASP_ERR_UNAVAILABLE);
        }
        let head = asprena_core::math::Pose::new(glam::Vec3::new(0.0, 1.7, 0.0), glam::Quat::IDENTITY);
        ps.set_vr([Some(head), None, None], [None, Some(0.4)]);
        unsafe {
            assert_eq!(host_vr_get_pose(h, ASP_ANCHOR_HEAD, &mut out), ASP_OK);
            assert_eq!(out.position.y, 1.7);
            assert_eq!(host_vr_get_pose(h, ASP_ANCHOR_LEFT_HAND, &mut out), ASP_ERR_UNAVAILABLE);
            assert_eq!(host_vr_get_pose(h, ASP_ANCHOR_SPACE, &mut out), ASP_OK);
            assert_eq!(host_vr_get_battery(h, 1, &mut f), ASP_OK);
            assert_eq!(f, 0.4);
            assert_eq!(host_vr_get_battery(h, 2, &mut f), ASP_ERR_INVALID);
        }
        assert_eq!(get(h, "host.hidden").0, ASP_ERR_UNAVAILABLE);
        ps.set_host_value("hidden", Some("true".into()));
        assert_eq!(get(h, "host.hidden"), (ASP_OK, "true".into()));
        ps.set_host_value("view", Some(pose_text(&head)));
        assert_eq!(get(h, "host.view").1, "0 1.7 0 0 0 0 1");
        ps.set_host_value("hidden", None);
        assert_eq!(get(h, "host.hidden").0, ASP_ERR_UNAVAILABLE);
        assert_eq!(get(h, "plain").0, ASP_ERR_NOT_FOUND);
    }

    #[test]
    fn poses_round_trip_and_bad_ones_are_refused() {
        let p = asprena_core::math::Pose::new(glam::Vec3::new(0.1, 1.5, -2.0), glam::Quat::from_rotation_y(0.7));
        let back = pose_from_ld(&pose_to_ld(&p)).unwrap();
        assert!(back.position.distance(p.position) < 1e-6 && back.rotation.angle_between(p.rotation) < 1e-4);
        let mut zero = pose_to_ld(&p);
        zero.rotation = AspQuat::default();
        assert!(pose_from_ld(&zero).is_none());
        let mut nan = pose_to_ld(&p);
        nan.position.x = f32::NAN;
        assert!(pose_from_ld(&nan).is_none());
    }

    #[test]
    fn move_screen_keeps_a_finite_width() {
        let ps = Plugins::new(None);
        let c = test_ctx(&ps);
        let h = test_h(&c);
        let s = |v: &str| AspStr { ptr: v.as_ptr(), len: v.len() };
        let o = unsafe { host_overlay_create(h, s("k"), s("K")) };
        assert_ne!(o, 0);
        let p = AspPlacement {
            anchor: ASP_ANCHOR_SPACE,
            anchor_overlay: 0,
            offset: pose_to_ld(&asprena_core::math::Pose::default()),
            width_m: 1.0,
        };
        assert_eq!(unsafe { host_overlay_request_placement(h, o, &p) }, ASP_OK);
        ps.move_screen(o, &asprena_core::math::Pose::default(), f32::NAN);
        let mut out = p;
        assert_eq!(unsafe { host_overlay_get_placement(h, o, &mut out) }, ASP_OK);
        assert_eq!(out.width_m, 1.0, "a NaN scale changes nothing");
        ps.move_screen(o, &asprena_core::math::Pose::default(), 2.0);
        assert_eq!(unsafe { host_overlay_get_placement(h, o, &mut out) }, ASP_OK);
        assert_eq!(out.width_m, 2.0);
        // A bad offset is refused at request time, not stored.
        let mut bad = p;
        bad.offset.position.x = f32::NAN;
        assert_eq!(unsafe { host_overlay_request_placement(h, o, &bad) }, ASP_ERR_INVALID);
    }

    #[test]
    fn manifest_kinds() {
        assert!(is_abi_manifest("id = 'a'\nname = 'A'\nversion = '1'\nabi = 1\ndll = 'a.dll'\n"));
        assert!(!is_abi_manifest("id = 'a'\nname = 'A'\nversion = '1'\n[runtime]\ntype = 'process'\n"));
        assert!(!is_abi_manifest("not toml ["));
        assert!(Manifest::parse("id = 'a b'\nname = 'A'\nversion = '1'\nabi = 1\ndll = 'a.dll'\n").is_err());
        let long = format!("id = '{}'\nname = 'A'\nversion = '1'\nabi = 1\ndll = 'a.dll'\n", "a".repeat(129));
        assert!(Manifest::parse(&long).is_err(), "an id too long for the crash file");
        for id in ["", ".", "..", ".a", "a."] {
            let text = format!("id = '{id}'\nname = 'A'\nversion = '1'\nabi = 1\ndll = 'a.dll'\n");
            assert!(Manifest::parse(&text).is_err(), "{id:?} could not be approved and revoked as its own folder");
        }
        assert!(Manifest::parse("id = 'a'\nname = 'A'\nversion = '1'\nabi = 1\ndll = '..\\\\a.dll'\n").is_err());
        let m = Manifest::parse(
            "id = 'a'\nname = 'A'\nversion = '1'\nabi = 1\ndll = 'a.dll'\n[[setting]]\nkey = 'k'\nlabel = 'K'\nkind = 'choice'\ndefault = 'x'\nchoices = ['x', 'y']\n",
        )
        .unwrap();
        assert_eq!(m.settings[0].kind, SettingKind::Choice);
        assert!(Manifest::parse(
            "id = 'a'\nname = 'A'\nversion = '1'\nabi = 1\ndll = 'a.dll'\n[[setting]]\nkey = 'k'\nlabel = 'K'\nkind = 'choice'\ndefault = 'z'\nchoices = ['x']\n"
        )
        .is_err());
    }

    #[test]
    fn same_path_is_windows_lexical() {
        let p = Path::new;
        assert!(same_path(p(r"C:\Program Files\Asprena\plugins"), p(r"c:\program files\asprena\PLUGINS")));
        assert!(same_path(p(r"C:\a\b\"), p(r"C:\a\b")));
        assert!(same_path(p(r"\\?\C:\a\b"), p(r"C:\a\b")));
        assert!(same_path(p(r"C:\a\.\b"), p(r"C:/a/b")));
        assert!(same_path(p(r"\\?\UNC\srv\share\plugins"), p(r"\\srv\share\plugins")));
        assert!(!same_path(p(r"C:\a\b"), p(r"C:\a\c")));
        assert!(!same_path(p(r"a\b"), p(r"\\a\b")), "relative is not UNC");
        assert!(!same_path(p(r"a\b"), p(r"\a\b")), "relative is not rooted");
        assert!(!same_path(p(r"C:\a\..\b"), p(r"C:\b")), ".. is not resolved");
        assert!(!same_path(p(r"C:\a"), p(r"D:\a")));
        // Doubtful forms never match: they fall back to needing approval.
        assert!(!same_path(p(r"C:"), p(r"C:\")), "drive-relative is not the root");
        assert!(!same_path(p(r"C:plugins"), p(r"C:\plugins")));
        assert!(!same_path(p(r"C:plugins"), p(r"c:.\PLUGINS")), "drive-relative: . is not resolved either, approval decides");
        assert!(!same_path(p(r"C:plugins"), p(r"C:plugins")), "drive-relative never matches, not even itself");
        assert!(!same_path(p(r"\\./srv/share/plugins"), p(r"\\srv\share\plugins")), "a device path in / form is not UNC");
        assert!(!same_path(p(r"\\\srv\share\plugins"), p(r"\\srv\share\plugins")), "an empty server is not UNC");
        assert!(!same_path(p(r"\\/srv/share/plugins"), p(r"\\srv\share\plugins")));
        assert!(!same_path(p("C:\\plugins\\\u{130}"), p("C:\\plugins\\i\u{307}")), "case folding does not expand");
        assert!(!same_path(p(r"//?/C:/a/b"), p(r"C:\a\b")), "only a literal verbatim prefix is verbatim");
        assert!(!same_path(p(r"//srv/share/plugins"), p(r"\\srv\share\plugins")));
        assert!(!same_path(p(r"\\?\C:\a\.\b"), p(r"C:\a\b")), "verbatim . is literal");
        assert!(!same_path(p(r"\\?\C:\a\\b"), p(r"C:\a\b")), "verbatim doubled separator is literal");
        assert!(!same_path(p(r"\\.\C:\a"), p(r"C:\a")), "a device path is not a folder");
        assert!(!same_path(p(r"\\?\Volume{00000000-0000-0000-0000-000000000000}\plugins"), p(r"Volume{00000000-0000-0000-0000-000000000000}\plugins")));
        assert!(!same_path(p(r"\C:\a"), p(r"C:\a")), "a drive letter where no drive belongs");
        assert!(!same_path(p(r"C:\a:stream"), p(r"C:\a")));
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            // Names with unpaired surrogates: lossy text would collide them.
            let bad = |tail: u16| PathBuf::from(std::ffi::OsString::from_wide(&[0x43, 0x3a, 0x5c, 0xd800, tail]));
            assert!(!same_path(&bad(0x61), &bad(0x62)));
            assert!(!same_path(&bad(0x61), &bad(0x61)), "not even itself: approval decides");
        }
    }

    #[test]
    fn setting_set_refuses_a_name_that_reads_as_empty() {
        let ps = Plugins::new(None);
        let c = test_ctx(&ps);
        let h = test_h(&c);
        let v = AspStr { ptr: b"v".as_ptr(), len: 1 };
        // NULL with a nonzero len passes the len check but reads as "".
        let null = AspStr { ptr: std::ptr::null(), len: 1 };
        assert_eq!(unsafe { host_setting_set(h, null, v) }, ASP_ERR_INVALID);
        assert!(c.settings.borrow().is_empty(), "no empty key is kept");
    }

    #[test]
    fn retry_delay_doubles_to_a_cap() {
        let (base, cap) = (Duration::from_millis(100), Duration::from_secs(5));
        assert_eq!(retry_delay(1, base, cap), Duration::from_millis(100));
        assert_eq!(retry_delay(2, base, cap), Duration::from_millis(200));
        assert_eq!(retry_delay(6, base, cap), Duration::from_millis(3200));
        assert_eq!(retry_delay(7, base, cap), cap);
        assert_eq!(retry_delay(u32::MAX, base, cap), cap);
    }

    #[test]
    fn a_failing_settings_save_waits_but_a_forced_one_tries() {
        // plugin-settings is a file, so making the folder (and saving) fails.
        let dir = std::env::temp_dir().join(format!("asprena-save-backoff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("plugin-settings"), b"not a folder").unwrap();
        let ps = Plugins::new(Some(dir.clone()));
        let c = test_ctx(&ps);
        c.settings.borrow_mut().insert("k".into(), "v".into());
        c.settings_dirty.set(true);
        c.save_settings(false);
        assert_eq!(c.save_failures.get(), 1);
        assert!(c.settings_dirty.get(), "the change is kept for the retry");
        c.save_settings(false);
        assert_eq!(c.save_failures.get(), 1, "inside the backoff it does not write again");
        c.save_settings(true);
        assert_eq!(c.save_failures.get(), 2, "a save asked for outright tries anyway");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn asp_trunc_cuts_on_a_character_boundary() {
        let s = "あいうえお"; // 3 bytes each
        let a = AspStr { ptr: s.as_ptr(), len: s.len() };
        assert_eq!(unsafe { asp_trunc(a, 7) }, "あい... [truncated]", "not half of う");
        assert_eq!(unsafe { asp_trunc(a, 6) }, "あい... [truncated]");
        assert_eq!(unsafe { asp_trunc(a, s.len()) }, s);
        let b = AspStr { ptr: b"abcdef".as_ptr(), len: 6 };
        assert_eq!(unsafe { asp_trunc(b, 3) }, "abc... [truncated]");
        // A NULL or over-long string reads as empty, with no truncated marker.
        let null = AspStr { ptr: std::ptr::null(), len: 2000 };
        assert_eq!(unsafe { asp_trunc(null, 1024) }, "");
        let huge = AspStr { ptr: b"abc".as_ptr(), len: AspStr::MAX_LEN + 1 };
        assert_eq!(unsafe { asp_trunc(huge, 1024) }, "");
    }

    #[test]
    fn host_str_pose_and_views_changed() {
        let ps = Plugins::new(None);
        let c = test_ctx(&ps);
        let h = test_h(&c);
        let head = asprena_core::math::Pose::new(glam::Vec3::new(0.0, 1.7, 0.0), glam::Quat::IDENTITY);
        ps.set_host_pose("host.view", Some(&head));
        assert_eq!(ps.shared.host_values.borrow().get("host.view").map(String::as_str), Some("0 1.7 0 0 0 0 1"));
        ps.set_host_pose("host.view", None);
        assert!(!ps.shared.host_values.borrow().contains_key("host.view"));
        ps.set_host_str("host.hidden", Some("false"));
        ps.set_host_str("host.hidden", Some("false"));
        assert_eq!(ps.shared.host_values.borrow().get("host.hidden").map(String::as_str), Some("false"));
        let g0 = ps.views_changed();
        push_log(&ps.shared, "t", "hello".into());
        assert_ne!(ps.views_changed(), g0);
        let g1 = ps.views_changed();
        let k = AspStr { ptr: b"k".as_ptr(), len: 1 };
        let v = AspStr { ptr: b"v".as_ptr(), len: 1 };
        unsafe { assert_eq!(host_setting_set(h, k, v), ASP_OK) };
        assert_ne!(ps.views_changed(), g1);
    }
}
