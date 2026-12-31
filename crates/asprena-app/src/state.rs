use std::time::Instant;

use asprena_core::time::LocalTime;
use glam::Vec2;
use asprena_core::config::{
    AppPaths, CaptureSource, Config, CropRect, Hand, Language, MediaVisibility, PanelConfig, WristMenuAnchor,
};
use asprena_core::i18n::tr;
use asprena_core::math::{PanelPlane, Pose};
use asprena_core::media::{BatteryState, NowPlaying};
use asprena_core::notifications::{Notification, NotificationJournal, NotificationKind};
use asprena_core::plugin::{PluginManifest, PluginRuntime, PluginSettingValue, PluginSettings};
use asprena_core::stats::PerfSnapshot;
use asprena_core::theme::Theme;
use asprena_core::wrist_place::{default_place, ControllerKind};

/// Sections that open above the wrist menu bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WristMenuExtra {
    Media,
    Performance,
    Notifications,
    /// Pick a display or window to show as a new panel.
    AddPanel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SurfaceId {
    Panel(usize),
    Keyboard,
    WristMenu,
    Settings,
    Toast,
    Tutorial,
    /// The icon and the name, when SteamVR starts.
    Splash,
    Desktop,
    /// Laser beam texture shared by both hands.
    Laser,
    /// A DLL plugin's screen (dllplugin overlay handle). Drawn by the plugin.
    Plugin(u64),
}

impl SurfaceId {
    pub fn key(&self, panels: &[PanelRuntime]) -> String {
        match self {
            SurfaceId::Panel(i) => panels
                .get(*i)
                .map(|p| format!("panel:{}", p.id))
                .unwrap_or_else(|| "panel:missing".into()),
            SurfaceId::Keyboard => "keyboard".into(),
            SurfaceId::WristMenu => "wrist_menu".into(),
            SurfaceId::Settings => "settings".into(),
            SurfaceId::Toast => "toast".into(),
            SurfaceId::Tutorial => "tutorial".into(),
            SurfaceId::Splash => "splash".into(),
            SurfaceId::Desktop => "desktop".into(),
            SurfaceId::Laser => "laser".into(),
            SurfaceId::Plugin(o) => format!("plugin:{o}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    General,
    Appearance,
    Panels,
    Input,
    Keyboard,
    WristMenu,
    Notifications,
    Plugins,
    About,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 9] = [
        SettingsTab::General,
        SettingsTab::Appearance,
        SettingsTab::Panels,
        SettingsTab::Input,
        SettingsTab::Keyboard,
        SettingsTab::WristMenu,
        SettingsTab::Notifications,
        SettingsTab::Plugins,
        SettingsTab::About,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Self::General => "tab.general",
            Self::Appearance => "tab.appearance",
            Self::Panels => "tab.panels",
            Self::Input => "tab.input",
            Self::Keyboard => "tab.keyboard",
            Self::WristMenu => "tab.wrist_menu",
            Self::Notifications => "tab.notifications",
            Self::Plugins => "tab.plugins",
            Self::About => "tab.about",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum UiAction {
    ReloadConfig,
    ResetConfig,
    Quit,
    SetRunAsAdmin(bool),
    /// Opens the install screen; with "turn on admin mode too" ticked.
    OpenInstall,
    /// After an install: start the installed copy and exit.
    RestartInstalled,
    CloseInstall,
    /// Installs this copy (asks UAC); with admin mode on.
    Install(bool),
    /// Looks for a new version now (update.rs).
    CheckUpdate,
    /// Puts in the downloaded update.
    InstallUpdate,
    /// Puts the "not installed" notice away for good.
    CloseInstallNotice,
    ToggleSettings,
    ToggleKeyboard,
    ToggleDeck,
    ToggleWristMenu,
    Recenter,
    TogglePin(String),
    ToggleLock(String),
    RemovePanel(String),
    AddPanel(CaptureSource),
    RefreshSources,
    TestNotification,
    ClearNotifications,
    TestSound,
    TestHaptics,
    SwitchProfile(String),
    SaveProfileAs(String),
    DeleteProfile(String),
    DuplicateProfile(String),
    /// Show the profile files that can be imported.
    ImportProfile,
    ImportProfileFile(std::path::PathBuf),
    ExportProfile,
    OpenConfigFolder,
    OpenLogFolder,
    OpenPluginFolder,
    OpenUrl(String),
    /// Opens the image picker for the wallpaper.
    SetWallpaper,
    ClearWallpaper,
    ReloadPlugins,
    RestartPlugin(String),
    /// Admin mode: approve a plugin (one UAC prompt; approval.rs).
    ApprovePlugin(String),
    /// Admin mode: delete a plugin's approved copy (UAC).
    RevokePlugin(String),
    SetPluginEnabled(String, bool),
    SetPluginSetting(String, String, PluginSettingValue),
    /// Controller bindings of plugin actions (target key "plugin:<id>/<action>").
    BindingRecord(String),
    BindingCancel,
    BindingSet(String, String),
    BindingUnbind(String),
    BindingReset(String),
    /// Puts the text on the clipboard.
    CopyText(String),
    /// Switch the keyboard between the desktop and the VR game.
    ToggleKeyTarget,
    /// A key pressed on the keyboard: its sound, and the vibration of the hand.
    KeyboardKey(Hand),
    /// PC keyboard key: scan code, E0 flag, held modifiers, and the text it
    /// types into Asprena's own text fields.
    PcKey {
        scan: u16,
        extended: bool,
        mods: asprena_core::pc_keyboard::PcModifiers,
        text: Option<char>,
    },
    SetLanguage(Language),
    OpenWindowsNotificationSettings,

    ResetPerf,
    DismissToast(u64),
    ReplayTutorial,
    SetMediaPlayPause,
    SetMediaNext,
    SetMediaPrevious,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CaptureStatus {
    Waiting,
    Live { width: u32, height: u32, fps: f32 },
    Error(String),
    Paused,
}

impl CaptureStatus {
    pub fn short(&self) -> String {
        match self {
            Self::Waiting => "Waiting".into(),
            Self::Live { fps, .. } => format!("{fps:.0} fps"),
            Self::Error(e) => format!("Error: {e}"),
            Self::Paused => "Paused".into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct PanelRuntime {
    pub id: String,
    pub source: CaptureSource,
    pub status: CaptureStatus,
    pub plane: PanelPlane,
    pub surface_size: (u32, u32),
    pub last_capture: Instant,
    /// Since when it is not shown in VR (None while it is); its capture closes after
    /// `deck::LET_GO_AFTER`.
    pub hidden_since: Option<Instant>,
    pub hovered: bool,
    pub capture_size: (u32, u32),
    pub capture_frame: Option<crate::capture::CaptureFrame>,
    pub frame_counter: u64,
    pub visible: bool,
}

impl PanelRuntime {
    pub fn new(cfg: &PanelConfig) -> Self {
        let (w, h) = surface_size_for(cfg, (1920, 1080));
        Self {
            id: cfg.id.clone(),
            source: cfg.source.clone(),
            status: CaptureStatus::Waiting,
            plane: PanelPlane::new(Default::default(), cfg.width_m, cfg.width_m * 9.0 / 16.0),
            surface_size: (w, h),
            last_capture: Instant::now() - std::time::Duration::from_secs(5),
            hidden_since: None,
            hovered: false,
            capture_size: (0, 0),
            capture_frame: None,
            frame_counter: 0,
            visible: cfg.visible,
        }
    }

    pub fn aspect(&self) -> f32 {
        if self.capture_size.0 > 0 && self.capture_size.1 > 0 {
            self.capture_size.0 as f32 / self.capture_size.1 as f32
        } else {
            16.0 / 9.0
        }
    }

    pub fn set_capture_size(&mut self, w: u32, h: u32, cfg: &PanelConfig) {
        self.capture_size = (w, h);
        let (sw, sh) = surface_size_for(cfg, (w, h));
        self.surface_size = (sw, sh);
    }
}

/// Height of the title bar drawn above a captured panel, in surface pixels.
pub const PANEL_BAR_PX: f32 = 46.0;

/// Surface (texture) size for a panel: the cropped capture scaled to a width
/// between 1280 and 1920 px, plus the title bar on top.
pub fn surface_size_for(cfg: &PanelConfig, capture: (u32, u32)) -> (u32, u32) {
    let (cw, ch) = if capture.0 == 0 || capture.1 == 0 {
        (1920, 1080)
    } else {
        capture
    };
    let c = cfg.crop;
    let cw_eff = (cw as f32 * (1.0 - c.left - c.right)).max(16.0);
    let ch_eff = (ch as f32 * (1.0 - c.top - c.bottom)).max(16.0);
    let aspect = if cfg.aspect_override > 0.05 {
        cfg.aspect_override
    } else {
        cw_eff / ch_eff
    }
    .clamp(0.25, 6.0);
    let w = cw_eff.clamp(1280.0, 1920.0);
    let content_h = (w / aspect).clamp(200.0, 2400.0);
    let bar = if cfg.show_bar { PANEL_BAR_PX } else { 0.0 };
    (w.round() as u32, (content_h + bar).round() as u32)
}
/// What decides where on a panel the laser lands.
///
/// offset_x_m / offset_y_m are deliberately not part of the shape: no
/// settings UI edits them (they only arrive by hand-editing the config
/// and reloading), so they can never be dragged on the panel itself and
/// need no deferral. If an offset slider is ever added, add them here.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelShape {
    width_m: f32,
    distance_m: f32,
    yaw_deg: f32,
    pitch_deg: f32,
    local_pose: Option<[f32; 7]>,
    curvature: f32,
    crop: CropRect,
}

impl PanelShape {
    fn of(p: &PanelConfig) -> Self {
        Self {
            width_m: p.width_m,
            distance_m: p.distance_m,
            yaw_deg: p.yaw_deg,
            pitch_deg: p.pitch_deg,
            local_pose: p.local_pose,
            curvature: p.curvature,
            crop: p.crop,
        }
    }

    fn put(&self, p: &mut PanelConfig) {
        (p.width_m, p.distance_m) = (self.width_m, self.distance_m);
        (p.yaw_deg, p.pitch_deg, p.local_pose) = (self.yaw_deg, self.pitch_deg, self.local_pose);
        (p.curvature, p.crop) = (self.curvature, self.crop);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VrStatus {
    Disabled,
    Waiting,
    Connected,
    Mock,
    Error,
}

#[derive(Clone, Debug)]
pub struct SourceInfo {
    pub kind: SourceKind,
    pub title: String,
    pub detail: String,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
    pub hwnd: u64,
    pub monitor_index: u32,
    /// A monitor's device path (see `CaptureSource::Monitor`).
    pub monitor_device: String,
    pub process: String,
}

impl SourceInfo {
    pub fn capture_source(&self) -> CaptureSource {
        match self.kind {
            SourceKind::Monitor => CaptureSource::Monitor {
                index: self.monitor_index,
                device: self.monitor_device.clone(),
            },
            SourceKind::Window => CaptureSource::Window {
                hwnd: self.hwnd,
                title: self.title.clone(),
                process: self.process.clone(),
            },
        }
    }

    /// Already shown as one of these panels.
    pub fn is_added(&self, panels: &[PanelConfig]) -> bool {
        panels.iter().any(|p| match (&p.source, self.kind) {
            (CaptureSource::Monitor { .. }, SourceKind::Monitor) => {
                p.source.matches_monitor(self.monitor_index, &self.monitor_device)
            }
            (CaptureSource::Window { hwnd, .. }, SourceKind::Window) => *hwnd == self.hwnd,
            _ => false,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    Monitor,
    Window,
}

#[derive(Clone, Debug)]
pub struct PluginView {
    pub manifest: PluginManifest,
    pub enabled: bool,
    pub running: bool,
    pub error: Option<String>,
    pub settings: PluginSettings,
    pub log: Vec<String>,
    /// Not approved (admin mode) or not allowed (normal mode); Some(true): approved
    /// once, then changed.
    pub unapproved: Option<bool>,
    /// What its plugin.toml asks for.
    pub input_send: bool,
    pub layout: bool,
    /// Asprena runs in admin mode.
    pub admin: bool,
    /// Admin mode: it has an approved copy, which can be revoked.
    pub revocable: bool,
    /// A hosted plugin: the plugin that runs it (shown nested under it).
    pub parent: Option<String>,
}

impl PluginView {
    pub fn new(manifest: PluginManifest, enabled: bool, settings: PluginSettings) -> Self {
        Self {
            manifest,
            enabled,
            running: false,
            error: None,
            settings,
            log: Vec::new(),
            unapproved: None,
            input_send: false,
            layout: false,
            admin: false,
            revocable: false,
            parent: None,
        }
    }
    pub fn runtime_label(&self) -> &'static str {
        match self.manifest.runtime {
            PluginRuntime::Process => "process",
            PluginRuntime::Dll => "dll",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct KeyboardUiState {
    /// PC keyboard: one-shot modifiers for the next key.
    pub pc_mods: asprena_core::pc_keyboard::PcModifiers,
    /// PC keyboard: modifiers locked by a double tap (stay on until tapped again).
    pub pc_locked: asprena_core::pc_keyboard::PcModifiers,
    /// PC keyboard: the last modifier tap, to spot a double tap.
    pub pc_mod_tap: Option<(asprena_core::pc_keyboard::PcKind, Instant)>,
    /// PC keyboard: the key each hand holds down (row, column).
    pub pc_held: [Option<(usize, usize)>; 2],
    /// PC keyboard: whose key repeats (that pressed last), and when it does next.
    pub pc_repeat: Option<(asprena_gui::Hand, Instant)>,
    /// The Windows keyboard is a Japanese (JIS) one.
    pub jis_hardware: bool,
    /// Windows Caps Lock is on (key labels show capitals).
    pub caps_lock: bool,
    /// Where typed keys go: the desktop's front window or the VR game.
    pub target: KeyTarget,
    /// Name of the running VR game (from SteamVR), for the header.
    pub vr_app_name: Option<String>,
}

/// Where the keyboard sends keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum KeyTarget {
    /// The front window on the desktop (opened with panels showing).
    #[default]
    Desktop,
    /// The VR game, whatever window is in front (opened without panels,
    /// or by a plugin).
    VrApp,
}

#[derive(Clone, Debug, Default)]
pub struct PointerState {
    pub active: bool,
    pub surface: Option<SurfaceId>,
    pub panel: Option<usize>,
    pub uv: Vec2,
}

#[derive(Clone, Debug, Default)]
pub struct TutorialState {
    pub active: bool,
    pub step: usize,
    /// Whether what the page asks for was so in the last tick (see `ui::tutorial::follow`).
    pub was: Option<bool>,
    /// When what the page asks for was done.
    pub done_at: Option<Instant>,
    pub right_clicked: bool,
}

#[derive(Clone, Debug)]
pub struct PlatformInfo {
    pub os: String,
    pub gpu: String,
    pub steamvr: String,
    pub notification_access: crate::winnotify::Access,
}

impl Default for PlatformInfo {
    fn default() -> Self {
        Self {
            os: "Unknown".into(),
            gpu: "Unknown".into(),
            steamvr: "Not detected".into(),
            notification_access: crate::winnotify::Access::Unknown,
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub cfg: Config,
    pub paths: AppPaths,
    pub theme: Theme,
    pub system_dark: bool,
    pub journal: NotificationJournal,
    pub media: NowPlaying,
    pub battery: BatteryState,
    pub perf: PerfSnapshot,
    pub perf_counters: asprena_core::stats::PerfCounters,
    pub panels: Vec<PanelRuntime>,
    pub sources: Vec<SourceInfo>,
    pub plugins: Vec<PluginView>,
    /// Plugin actions and their controller bindings (settings page, input tab).
    pub binding_rows: Vec<BindingRow>,
    /// Recording a binding: (target key, what was pressed so far).
    pub binding_recording: Option<(String, String)>,
    /// Text being edited per target key (input tab).
    pub binding_drafts: std::collections::HashMap<String, String>,
    pub vr: VrStatus,
    pub vr_error: Option<String>,
    pub settings_tab: SettingsTab,
    /// The About tab shows what changed in each version.
    pub changelog_open: bool,
    pub settings_open: bool,
    pub keyboard_open: bool,
    pub keyboard: KeyboardUiState,
    pub wrist_menu_open: bool,
    /// "Move the wrist menu": it stays shown and the other hand can grab it.
    pub wrist_menu_edit: bool,
    pub deck_visible: bool,
    /// Whether the keyboard was open when double X hid everything, so
    /// showing again restores it.
    pub hidden_open: Option<bool>,
    /// Extra section shown above the wrist menu bar.
    pub wrist_menu_extra: Option<WristMenuExtra>,
    pub tutorial: TutorialState,
    pub pointer: PointerState,
    pub actions: Vec<UiAction>,
    pub selected_panel: Option<String>,
    /// The panel a controller holds a mouse button on.
    pub pressed_panel: Option<String>,
    /// What the settings changed on that panel, until the button is let go.
    pub waiting_shape: Option<(String, PanelShape)>,
    pub dirty: bool,
    pub platform: PlatformInfo,
    pub config_warning: Option<String>,
    pub recent_notifications: usize,
    pub now: LocalTime,
    pub wallpaper: crate::ui::wallpaper::Shared,
    pub plugin_selected: Option<usize>,
    pub profile_name_edit: String,
    /// Pressed once, and when: see `parts::press_twice`.
    pub armed: Option<(asprena_gui::Id, f64)>,
    /// Profile files offered for import (Some while the list is open).
    pub profile_files: Option<Vec<std::path::PathBuf>>,
    pub language: Language,
    pub hmd_pose: Pose,
    pub hmd_valid: bool,
    /// SteamVR lets overlays keep input from the game; None: not known (only read while the
    /// Input tab shows).
    pub steamvr_keeps_from_game: Option<bool>,
    pub dashboard_visible: bool,
    pub left_device: Option<u32>,
    pub right_device: Option<u32>,
    pub left_device_pose: Option<Pose>,
    pub right_device_pose: Option<Pose>,
    pub controllers: [Option<ControllerKind>; 2],
    pub last_menu: bool,
    pub vr_input: crate::vr::VrInputState,
    pub wrist_menu_look: asprena_core::wrist_place::WristLook,
    /// Accent colour of the Windows desktop (polled while "dynamic accent" is on).
    pub system_accent: Option<asprena_core::theme::Accent>,
    pub accent_polled: Option<Instant>,
    pub install: InstallUi,
    pub update: UpdateUi,
    /// The notice of this version was put away for this run.
    pub update_later: Option<String>,
}

/// Where updating stands (update.rs), shown on the About tab.
#[derive(Clone, Debug, PartialEq)]
pub enum UpdateUi {
    /// This build cannot update itself (no key built in).
    Off,
    Idle,
    Looking,
    Latest,
    /// This newer version is out, not downloaded yet: Update downloads it.
    Found(String),
    /// Update was pressed: downloading the newest, then putting it in.
    Getting,
    /// Downloaded and checked: this version can be put in.
    Ready(String),
    /// Chosen in VR, where the UAC prompt cannot be seen: put in once SteamVR ends.
    AfterVr(String),
    Installing,
    Failed(String),
}

/// Where this copy stands (installed or not) and what the install screen
/// shows (install.rs, ui/install.rs).
#[derive(Clone, Debug)]
pub struct InstallUi {
    /// Admin mode may start this copy (an installed one).
    pub admin_allowed: bool,
    /// The UAC helper that belongs to admin mode (looked at when elevated only).
    pub uac_helper: asprena_core::uac::Installed,
    /// Not installed: the notice and the install button are shown.
    pub offer: bool,
    /// Where it installs (`<Program Files>\Asprena`).
    pub dir: String,
    /// The install screen is open; with "turn on admin mode too".
    pub page: Option<bool>,
    /// The plugins that come with this copy: id, name (i18n.rs), and whether it is to run.
    pub plugins: Vec<(&'static str, &'static str, bool)>,
    /// `plugins` beside this exe holds something else (it is not installed).
    pub local_plugins: bool,
    /// Waiting for UAC and the installer.
    pub busy: bool,
    /// Installed: the screen says so and waits for "restart".
    pub done: bool,
    pub error: Option<String>,
}

impl Default for InstallUi {
    /// As in an installed copy.
    fn default() -> Self {
        Self {
            admin_allowed: true,
            uac_helper: Default::default(),
            offer: false,
            dir: String::new(),
            page: None,
            plugins: Vec::new(),
            local_plugins: false,
            busy: false,
            done: false,
            error: None,
        }
    }
}

impl AppState {
    /// The panel at `i` is shown in VR now: turned on; the deck shown, or the panel pinned
    /// (pinned panels stay when the deck is hidden).
    pub fn panel_on_show(&self, i: usize) -> bool {
        self.cfg.panels.get(i).is_some_and(|p| {
            p.visible && (self.deck_visible || p.pinned)
        })
    }

    pub fn new(cfg: Config, paths: AppPaths, config_warning: Option<String>) -> Self {
        let now = LocalTime::now();
        let language = cfg.general.language;
        // system_dark starts true until the first poll reads the OS choice.
        let theme = Theme::from_mode(cfg.appearance.theme, cfg.appearance.accent, true);
        let panels = cfg.panels.iter().map(PanelRuntime::new).collect();
        let mut journal = NotificationJournal::new();
        journal.configure(
            cfg.notifications.enabled,
            cfg.notifications.popup_seconds,
            cfg.notifications.history_seconds,
            cfg.notifications.max_history,
            cfg.notifications.sound,
        );
        let keyboard = KeyboardUiState::default();
        let mut state = Self {
            cfg,
            paths,
            theme,
            system_dark: true,
            journal,
            media: NowPlaying::default(),
            battery: BatteryState::default(),
            perf: PerfSnapshot::default(),
            perf_counters: asprena_core::stats::PerfCounters::new(),
            panels,
            sources: Vec::new(),
            plugins: Vec::new(),
            binding_rows: Vec::new(),
            binding_recording: None,
            binding_drafts: Default::default(),
            vr: VrStatus::Waiting,
            vr_error: None,
            settings_tab: SettingsTab::General,
            changelog_open: false,
            settings_open: false,
            keyboard_open: false,
            keyboard,
            wrist_menu_open: false,
            wrist_menu_edit: false,
            deck_visible: true,
            hidden_open: None,
            wrist_menu_extra: None,
            tutorial: TutorialState::default(),
            pointer: PointerState::default(),
            actions: Vec::new(),
            selected_panel: None,
            pressed_panel: None,
            waiting_shape: None,
            dirty: false,
            platform: PlatformInfo::default(),
            config_warning,
            recent_notifications: 0,
            now,
            wallpaper: Default::default(),
            plugin_selected: None,
            profile_name_edit: String::new(),
            armed: None,
            profile_files: None,
            language,
            hmd_pose: Pose::default(),
            hmd_valid: false,
            steamvr_keeps_from_game: None,
            dashboard_visible: false,
            left_device: None,
            right_device: None,
            left_device_pose: None,
            right_device_pose: None,
            controllers: [None; 2],
            last_menu: false,
            vr_input: Default::default(),
            wrist_menu_look: Default::default(),
            system_accent: None,
            accent_polled: None,
            install: InstallUi::default(),
            update: UpdateUi::Off,
            update_later: None,
        };
        if !state.cfg.tutorial_done {
            state.tutorial.active = true;
        }
        state
    }

    pub fn t(&self, key: &'static str) -> &'static str {
        tr(self.language, key)
    }

    pub fn refresh_theme(&mut self) {
        let accent = match self.system_accent {
            Some(a) if self.cfg.appearance.dynamic_accent => a,
            _ => self.cfg.appearance.accent,
        };
        self.theme = Theme::from_mode(
            self.cfg.appearance.theme,
            accent,
            self.system_dark,
        );
    }

    pub fn set_language(&mut self, lang: Language) {
        self.language = lang;
        self.cfg.general.language = lang;
        self.dirty = true;
    }

    pub fn notify(&mut self, n: Notification) {
        // Only a notification the journal actually showed counts as
        // recent or dirties the config; a dropped one changes nothing.
        if self.journal.push(n) {
            self.recent_notifications += 1;
            self.dirty = true;
        }
    }

    pub fn toast(
        &mut self,
        title: impl Into<String>,
        body: impl Into<String>,
        kind: NotificationKind,
    ) {
        let mut n = Notification::new("Asprena", title, body).kind(kind);
        n.ttl_sec = self.cfg.notifications.popup_seconds;
        self.notify(n);
    }

    /// A short message to the user, shown as a toast for a few seconds.
    pub fn status(&mut self, text: impl Into<String>) {
        self.journal.flash(&text.into(), 3.0);
    }

    pub fn push_action(&mut self, a: UiAction) {
        self.actions.push(a);
    }

    pub fn sync_panels(&mut self) {
        // Usually the same panels in the same order: then only their settings are copied.
        let same = self.panels.len() == self.cfg.panels.len()
            && self.panels.iter().zip(&self.cfg.panels).all(|(p, c)| p.id == c.id);
        if !same {
            let mut old = std::mem::take(&mut self.panels);
            for cfg in &self.cfg.panels {
                // A second panel with an id already taken in this sync
                // (duplicate ids in a hand-edited config) gets fresh
                // runtime state, not a clone sharing the first panel's
                // capture frame and counters.
                let p = match old.iter().position(|p| p.id == cfg.id) {
                    Some(i) => old.swap_remove(i),
                    None => PanelRuntime::new(cfg),
                };
                self.panels.push(p);
            }
        }
        for (p, cfg) in self.panels.iter_mut().zip(&self.cfg.panels) {
            if p.source != cfg.source {
                p.source = cfg.source.clone();
            }
            p.visible = cfg.visible;
            p.surface_size = surface_size_for(cfg, p.capture_size);
        }
        // References to panels that are gone go too: a stale pressed /
        // waiting id would defer edits on an unrelated panel that later
        // reuses the id.
        let gone = |id: &String| !self.cfg.panels.iter().any(|p| &p.id == id);
        if self.selected_panel.as_ref().is_some_and(gone) {
            self.selected_panel = None;
        }
        if self.pressed_panel.as_ref().is_some_and(gone) {
            self.pressed_panel = None;
        }
        if self.waiting_shape.as_ref().is_some_and(|(id, _)| gone(id)) {
            self.waiting_shape = None;
        }
    }

    pub fn selected_panel_index(&self) -> Option<usize> {
        self.selected_panel
            .as_ref()
            .and_then(|id| self.cfg.panels.iter().position(|p| &p.id == id))
    }

    /// Ties display panels to their display (settings from before kept only its number)
    /// and keeps their number in step with Windows' list, from the latest `sources`.
    pub fn tie_monitors(&mut self) {
        let monitors: Vec<&SourceInfo> = self.sources.iter().filter(|s| s.kind == SourceKind::Monitor).collect();
        if monitors.is_empty() {
            return;
        }
        let mut changed = false;
        for p in &mut self.cfg.panels {
            let CaptureSource::Monitor { index, device } = &mut p.source else { continue };
            if device.is_empty() {
                if let Some(m) = monitors.iter().find(|m| m.monitor_index == *index && !m.monitor_device.is_empty()) {
                    *device = m.monitor_device.clone();
                    changed = true;
                }
            } else if let Some(m) = monitors.iter().find(|m| m.monitor_device == *device) {
                if m.monitor_index != *index {
                    *index = m.monitor_index;
                    changed = true;
                }
            }
        }
        if changed {
            self.sync_panels();
            self.mark_dirty();
        }
    }

    /// Changes a panel from the settings. When that is done through the panel itself (it shows
    /// the settings window, and a controller drags a slider on it), its size and place wait
    /// until the button is let go: a panel that moved under the laser moved the slider too,
    /// which moved the panel again.
    ///
    /// The closure should not change the panel's id; if it does, the
    /// pressed / selected / waiting references follow to the new id and
    /// the shape deferral still applies to this edit.
    pub fn edit_panel<R>(&mut self, i: usize, edit: impl FnOnce(&mut PanelConfig) -> R) -> R {
        let before_id = self.cfg.panels[i].id.clone();
        let panel = &mut self.cfg.panels[i];
        let now = PanelShape::of(panel);
        // Only this panel's waiting shape is taken up again; another panel's stays
        // waiting for the button to be let go, instead of being silently dropped.
        if self.waiting_shape.as_ref().is_some_and(|(id, _)| *id == before_id) {
            if let Some((_, shape)) = self.waiting_shape.take() {
                shape.put(panel);
            }
        }
        let r = edit(panel);
        let pressed = self.pressed_panel.as_ref() == Some(&before_id);
        if panel.id != before_id {
            let new_id = panel.id.clone();
            if pressed {
                self.pressed_panel = Some(new_id.clone());
            }
            if self.selected_panel.as_ref() == Some(&before_id) {
                self.selected_panel = Some(new_id.clone());
            }
            if let Some((id, _)) = &mut self.waiting_shape {
                if *id == before_id {
                    *id = new_id;
                }
            }
        }
        if pressed {
            let panel = &mut self.cfg.panels[i];
            let new = PanelShape::of(panel);
            now.put(panel);
            if new != now {
                self.waiting_shape = Some((panel.id.clone(), new));
            }
        }
        r
    }

    /// No controller holds a button on a panel any more: what waited for that is done.
    pub fn panel_let_go(&mut self) {
        self.pressed_panel = None;
        let Some((id, shape)) = self.waiting_shape.take() else { return };
        if let Some(panel) = self.cfg.panels.iter_mut().find(|p| p.id == id) {
            shape.put(panel);
            self.mark_dirty();
        }
    }

    pub fn wrist_menu_visible(&self) -> bool {
        self.cfg.wrist_menu.enabled
            && (self.wrist_menu_open || self.wrist_menu_edit || self.wrist_menu_look.shown || self.cfg.wrist_menu.always_show_dock)
    }

    /// Puts a wrist menu nobody moved where the controller in use wants it.
    pub fn place_wrist_menu(&mut self) {
        if self.cfg.wrist_menu.auto_place {
            let usual = self.usual_wrist_place();
            let w = &mut self.cfg.wrist_menu;
            (w.offset_m, w.rotation_deg) = usual;
        }
    }

    /// Where the wrist menu lies on this controller until it is moved: offset (m), rotation (degrees).
    pub fn usual_wrist_place(&self) -> ([f32; 3], [f32; 3]) {
        let anchor = self.cfg.wrist_menu.anchor;
        default_place(self.controllers[usize::from(anchor == WristMenuAnchor::RightHand)].unwrap_or_default(), anchor)
    }

    /// Opens or closes the keyboard where it stands, deck shown or
    /// hidden: with the panels hidden the keyboard is how keys reach
    /// the VR game, so a toggle must show it at once, not only change
    /// what comes back with the deck. The remembered hidden state is
    /// kept in step, so showing the deck afterwards neither reopens
    /// a keyboard closed while hidden nor closes one opened there.
    pub fn set_keyboard_open(&mut self, open: bool) {
        self.keyboard_open = open;
        if !self.deck_visible {
            self.hidden_open = Some(open);
        }
    }

    pub fn toggle_settings(&mut self) {
        self.settings_open = !self.settings_open;
        self.changelog_open = false;
    }

    /// The first time a version runs: opens what changed in it, in the window.
    /// Not for someone new, who gets the tutorial, nor when that is turned off. Returns whether it was opened.
    pub fn show_changelog_once(&mut self) -> bool {
        const VERSION: &str = env!("CARGO_PKG_VERSION");
        if self.cfg.changelog_seen == VERSION {
            return false;
        }
        self.cfg.changelog_seen = VERSION.into();
        self.mark_dirty();
        let open = self.cfg.tutorial_done && self.cfg.general.show_changelog;
        if open {
            self.settings_tab = SettingsTab::About;
            self.changelog_open = true;
        }
        open
    }

    /// Hides or shows the deck. Hiding closes the keyboard and the settings; showing brings
    /// the keyboard back if it was open. The settings are no panel: they come only when asked
    /// for. What was opened while hidden stays open. Returns whether the deck is now shown.
    pub fn toggle_deck_state(&mut self) -> bool {
        if self.deck_visible {
            self.hidden_open = Some(self.keyboard_open);
            self.deck_visible = false;
            self.keyboard_open = false;
            self.settings_open = false;
            self.changelog_open = false;
        } else {
            self.deck_visible = true;
            self.keyboard_open |= self.hidden_open.take().unwrap_or(false);
        }
        self.deck_visible
    }

    /// A wrist-menu extra page that can no longer show (media with
    /// nothing loaded, notifications turned off) falls back to the
    /// performance page in the state itself, so what is drawn and
    /// what the load poller thinks is shown (`wrist_menu_extra`)
    /// agree. Called before the load poller reads it and again
    /// when the menu is drawn.
    pub fn normalize_wrist_extra(&mut self) {
        let stale = match self.wrist_menu_extra {
            Some(WristMenuExtra::Media) => !self.media_visible(),
            Some(WristMenuExtra::Notifications) => !self.cfg.wrist_menu.show_notifications,
            _ => false,
        };
        if stale {
            self.wrist_menu_extra = Some(WristMenuExtra::Performance);
        }
    }

    /// Whether the wrist menu offers its media page. `WhenPlaying`
    /// means a track is loaded, paused included: pausing from the
    /// media page must not take the page (and its resume button)
    /// away. It goes when nothing is loaded any more.
    pub fn media_visible(&self) -> bool {
        match self.cfg.wrist_menu.show_media {
            MediaVisibility::Always => true,
            MediaVisibility::Never => false,
            MediaVisibility::WhenPlaying => !self.media.is_empty(),
        }
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_set_through_itself_moves_only_when_let_go() {
        let mut s = AppState::new(Config::default(), AppPaths::for_test(std::env::temp_dir()), None);
        let (id, width) = (s.cfg.panels[0].id.clone(), s.cfg.panels[0].width_m);
        s.edit_panel(0, |p| p.width_m = 1.0);
        assert_eq!(s.cfg.panels[0].width_m, 1.0, "by the mouse: at once");
        s.pressed_panel = Some("another".into());
        s.edit_panel(0, |p| p.width_m = width);
        assert_eq!(s.cfg.panels[0].width_m, width, "through another panel: at once");

        s.pressed_panel = Some(id);
        s.edit_panel(0, |p| (p.width_m, p.crop.left, p.brightness) = (2.5, 0.2, 0.7));
        let p = &s.cfg.panels[0];
        assert_eq!((p.width_m, p.crop.left, p.brightness), (width, 0.0, 0.7), "only the shape waits");
        // The slider keeps showing what it was dragged to.
        assert_eq!(s.edit_panel(0, |p| p.width_m), 2.5);
        assert_eq!(s.cfg.panels[0].width_m, width);
        s.dirty = false;
        s.panel_let_go();
        assert_eq!((s.cfg.panels[0].width_m, s.cfg.panels[0].crop.left), (2.5, 0.2));
        assert!(s.dirty && s.waiting_shape.is_none() && s.pressed_panel.is_none());
    }

    #[test]
    fn editing_another_panel_keeps_the_waiting_shape() {
        let mut s = AppState::new(Config::default(), AppPaths::for_test(std::env::temp_dir()), None);
        let (id, width) = (s.cfg.panels[0].id.clone(), s.cfg.panels[0].width_m);
        let mut other = s.cfg.panels[0].clone();
        other.id = "other".into();
        s.cfg.panels.push(other);

        s.pressed_panel = Some(id);
        s.edit_panel(0, |p| p.width_m = 2.5);
        assert_eq!(s.cfg.panels[0].width_m, width, "the shape waits");
        // Editing another panel (by the mouse, say) while the button is still held
        // must not drop what is waiting.
        s.edit_panel(1, |p| p.width_m = 1.7);
        assert_eq!(s.cfg.panels[1].width_m, 1.7, "the other panel: at once");
        assert_eq!(s.cfg.panels[0].width_m, width, "still waiting");
        s.dirty = false;
        s.panel_let_go();
        assert_eq!(s.cfg.panels[0].width_m, 2.5, "applied when let go");
        assert!(s.dirty && s.waiting_shape.is_none());
    }

    #[test]
    fn sync_panels_cleans_stale_references_and_duplicate_ids_get_fresh_state() {
        let mut s = AppState::new(Config::default(), AppPaths::for_test(std::env::temp_dir()), None);
        let id = s.cfg.panels[0].id.clone();
        // Duplicate id: the second panel must not share runtime state.
        let dup = s.cfg.panels[0].clone();
        s.cfg.panels.push(dup);
        s.panels[0].frame_counter = 42;
        s.sync_panels();
        assert_eq!(s.panels.len(), 2);
        assert_eq!(s.panels[0].frame_counter, 42);
        assert_eq!(s.panels[1].frame_counter, 0, "fresh state, not a clone");
        // References to a panel that disappears are dropped.
        s.cfg.panels.clear();
        s.selected_panel = Some(id.clone());
        s.pressed_panel = Some(id.clone());
        s.waiting_shape = Some((id, PanelShape::of(&PanelConfig::default())));
        s.sync_panels();
        assert!(s.selected_panel.is_none() && s.pressed_panel.is_none() && s.waiting_shape.is_none());
    }

    #[test]
    fn edit_panel_id_change_is_followed_and_still_deferred() {
        let mut s = AppState::new(Config::default(), AppPaths::for_test(std::env::temp_dir()), None);
        let (id, width) = (s.cfg.panels[0].id.clone(), s.cfg.panels[0].width_m);
        s.pressed_panel = Some(id.clone());
        s.selected_panel = Some(id);
        s.edit_panel(0, |p| {
            p.id = "renamed".into();
            p.width_m = 2.5;
        });
        assert_eq!(s.cfg.panels[0].width_m, width, "shape still waits");
        assert_eq!(s.pressed_panel.as_deref(), Some("renamed"));
        assert_eq!(s.selected_panel.as_deref(), Some("renamed"));
        s.panel_let_go();
        assert_eq!(s.cfg.panels[0].width_m, 2.5);
    }

    #[test]
    fn surface_size_respects_aspect_override() {
        let mut cfg = PanelConfig::default();
        cfg.aspect_override = 4.0 / 3.0;
        let (w, h) = surface_size_for(&cfg, (1920, 1080));
        let bar = if cfg.show_bar { PANEL_BAR_PX } else { 0.0 };
        // The capture area (below the title bar) keeps the requested aspect.
        assert!((w as f32 / (h as f32 - bar) - 4.0 / 3.0).abs() < 0.02);
    }

    #[test]
    fn default_state_has_one_panel() {
        let root = std::env::temp_dir().join(format!("asprena-state-{}", std::process::id()));
        let cfg = Config::default();
        let state = AppState::new(cfg, AppPaths::for_test(root), None);
        assert_eq!(state.panels.len(), 1);
        assert!(state.deck_visible);
    }

    #[test]
    fn panels_on_show_follow_the_deck() {
        let root = std::env::temp_dir().join(format!("asprena-state-show-{}", std::process::id()));
        let mut state = AppState::new(Config::default(), AppPaths::for_test(root), None);
        assert!(state.panel_on_show(0));
        state.deck_visible = false;
        assert!(!state.panel_on_show(0));
        state.cfg.panels[0].pinned = true;
        assert!(state.panel_on_show(0));
        state.cfg.panels[0].visible = false;
        assert!(!state.panel_on_show(0));
        assert!(!state.panel_on_show(5));
    }

    #[test]
    fn the_changelog_opens_once_after_an_update() {
        let start = |tutorial_done, seen: &str| {
            let cfg = Config { tutorial_done, changelog_seen: seen.into(), ..Default::default() };
            AppState::new(cfg, AppPaths::for_test(std::env::temp_dir()), None)
        };
        let mut s = start(true, "0.0.1");
        assert!(s.show_changelog_once() && s.dirty);
        // In the window only: nothing opens in VR.
        assert_eq!((s.settings_tab, s.changelog_open, s.settings_open), (SettingsTab::About, true, false));
        assert!(!s.show_changelog_once());
        // The settings opened in VR do not start with it.
        s.toggle_settings();
        assert!(s.settings_open && !s.changelog_open);
        // Turned off: not for this version, also when turned on again later.
        let mut s = start(true, "0.0.1");
        s.cfg.general.show_changelog = false;
        assert!(!s.show_changelog_once() && !s.settings_open && !s.changelog_open);
        s.cfg.general.show_changelog = true;
        assert!(!s.show_changelog_once());
        // Someone new gets the tutorial, and nothing after it.
        let mut s = start(false, "");
        assert!(!s.show_changelog_once() && !s.changelog_open);
        s.cfg.tutorial_done = true;
        assert!(!s.show_changelog_once());
    }

    #[test]
    fn keyboard_and_settings_open_while_the_deck_is_hidden() {
        let mut s = AppState::new(Config::default(), AppPaths::for_test(std::env::temp_dir()), None);
        // As at startup: deck hidden, keyboard remembered open.
        (s.deck_visible, s.hidden_open) = (false, Some(true));
        // Toggling settings shows it at once, panels stay hidden.
        s.toggle_settings();
        assert!(s.settings_open && !s.deck_visible);
        s.toggle_settings();
        assert!(!s.settings_open);
        // The keyboard likewise, both ways.
        s.set_keyboard_open(true);
        assert!(s.keyboard_open && !s.deck_visible);
        s.set_keyboard_open(false);
        assert!(!s.keyboard_open);
        assert_eq!(s.hidden_open, Some(false));
        // Shown deck: hidden_open is not touched.
        (s.deck_visible, s.hidden_open) = (true, None);
        s.toggle_settings();
        s.set_keyboard_open(true);
        assert!(s.settings_open && s.keyboard_open && s.hidden_open.is_none());
        // Hide/show round trip: what was open comes back, and what
        // was closed while hidden stays closed on show.
        assert!(!s.toggle_deck_state());
        assert!(!s.keyboard_open && !s.settings_open);
        s.set_keyboard_open(true);
        s.set_keyboard_open(false);
        assert!(s.toggle_deck_state());
        assert!(!s.keyboard_open && !s.settings_open, "closed while hidden is not reopened, nor are the settings");
        // No remembered state at all: opening while hidden still
        // shows at once and survives showing the deck.
        (s.deck_visible, s.hidden_open, s.keyboard_open, s.settings_open) = (false, None, false, false);
        s.set_keyboard_open(true);
        assert!(s.keyboard_open && s.hidden_open == Some(true));
        assert!(s.toggle_deck_state());
        assert!(s.keyboard_open && !s.settings_open);
    }

    #[test]
    fn a_paused_track_keeps_the_media_page() {
        let mut s = AppState::new(Config::default(), AppPaths::for_test(std::env::temp_dir()), None);
        assert_eq!(s.cfg.wrist_menu.show_media, MediaVisibility::WhenPlaying);
        assert!(!s.media_visible(), "nothing loaded: no media page");
        s.media.title = "A song".into();
        s.media.playing = true;
        assert!(s.media_visible());
        s.media.playing = false;
        assert!(s.media_visible(), "paused: the page stays so it can resume");
        s.cfg.wrist_menu.show_media = MediaVisibility::Never;
        assert!(!s.media_visible());
        s.cfg.wrist_menu.show_media = MediaVisibility::Always;
        s.media.title.clear();
        assert!(s.media_visible());
        // The extra page follows: paused keeps Media, nothing
        // loaded (or Never) falls back to Performance in the state
        // itself, so the load poller reads the page actually shown.
        s.cfg.wrist_menu.show_media = MediaVisibility::WhenPlaying;
        s.media.title = "A song".into();
        s.media.playing = false;
        s.wrist_menu_extra = Some(WristMenuExtra::Media);
        s.normalize_wrist_extra();
        assert_eq!(s.wrist_menu_extra, Some(WristMenuExtra::Media), "paused: stays");
        s.media.title.clear();
        s.normalize_wrist_extra();
        assert_eq!(s.wrist_menu_extra, Some(WristMenuExtra::Performance), "empty: falls back");
        s.wrist_menu_extra = Some(WristMenuExtra::Notifications);
        s.cfg.wrist_menu.show_notifications = false;
        s.normalize_wrist_extra();
        assert_eq!(s.wrist_menu_extra, Some(WristMenuExtra::Performance));
    }

    #[test]
    fn actions_compare() {
        assert_eq!(UiAction::ToggleKeyboard, UiAction::ToggleKeyboard);
        assert_ne!(UiAction::ToggleKeyboard, UiAction::ToggleSettings);
    }
}

/// One plugin action on the settings page's binding list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BindingRow {
    /// "plugin:<id>/<action>"
    pub key: String,
    pub plugin: String,
    pub action: String,
    /// The binding in effect, as text.
    pub binding: Option<String>,
    /// The plugin's default (the user has not changed it).
    pub is_default: bool,
    /// The plugin's default was not given (taken or not understood).
    pub default_refused: bool,
    /// A single plain press: the game sees it too.
    pub shared_with_game: bool,
    /// Why the last change was refused: "unreadable", "reserved" or "taken:<other action>".
    pub error: Option<String>,
}
