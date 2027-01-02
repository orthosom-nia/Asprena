use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::theme::{Accent, ThemeMode};

pub const CONFIG_VERSION: u32 = 7;
pub const APP_NAME: &str = "Asprena";

/// Width ranges (metres) shared by config sanitize and grab-resize, so a
/// width one side allows is never snapped by the other. (The settings
/// sliders deliberately offer a narrower, everyday range inside these.)
pub const PANEL_WIDTH_M: (f32, f32) = (0.2, 6.0);
pub const KEYBOARD_WIDTH_M: (f32, f32) = (0.4, 3.0);
/// About where the keyboard bends right around the head at the usual distance: every key is as far
/// away as the middle. More only turns the ends away.
pub const KEYBOARD_CURVE: f32 = 0.3;
/// The same for panels, with room for wide ones that stand near.
pub const PANEL_CURVE: f32 = 0.2;
pub const WRIST_WIDTH_M: (f32, f32) = (0.15, 1.2);
pub const SETTINGS_WIDTH_M: (f32, f32) = (0.5, 3.0);

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub log_dir: PathBuf,
    pub plugin_dir: PathBuf,
    pub assets_dir: PathBuf,
    pub portable: bool,
    pub exe_dir: PathBuf,
}

impl AppPaths {
    pub fn resolve() -> Self {
        let exe = std::env::current_exe().ok();
        let exe_dir = exe
            .as_ref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let portable = exe_dir.join("asprena.portable").exists();
        if portable {
            return Self {
                config_dir: exe_dir.join("config"),
                data_dir: exe_dir.join("data"),
                log_dir: exe_dir.join("logs"),
                plugin_dir: exe_dir.join("plugins"),
                assets_dir: exe_dir.join("assets"),
                portable,
                exe_dir,
            };
        }

        let config_root = env_dir("APPDATA")
            .or_else(|| env_dir("XDG_CONFIG_HOME"))
            .or_else(|| env_dir("HOME").map(|h| h.join(".config")))
            .unwrap_or_else(|| exe_dir.clone());
        let data_root = env_dir("LOCALAPPDATA")
            .or_else(|| env_dir("XDG_DATA_HOME"))
            .or_else(|| env_dir("HOME").map(|h| h.join(".local/share")))
            .unwrap_or_else(|| config_root.clone());

        let config_dir = config_root.join(APP_NAME);
        let data_dir = data_root.join(APP_NAME);
        Self {
            config_dir: config_dir.clone(),
            data_dir: data_dir.clone(),
            log_dir: data_dir.join("logs"),
            plugin_dir: config_dir.join("plugins"),
            assets_dir: exe_dir.join("assets"),
            portable,
            exe_dir,
        }
    }

    pub fn for_test(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            log_dir: root.join("logs"),
            plugin_dir: root.join("plugins"),
            assets_dir: root.join("assets"),
            portable: true,
            exe_dir: root,
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }
    pub fn backup_file(&self) -> PathBuf {
        self.config_dir.join("config.toml.bak")
    }
    /// A copy of config.toml as it was at the last startup that read it
    /// cleanly (written once at startup, only when it changed). The last
    /// resort when both config.toml and the backup are damaged.
    pub fn last_good_file(&self) -> PathBuf {
        self.config_dir.join("config.toml.last-good")
    }

    /// The folders with everything this user keeps for Asprena (settings, plugins, logs), for
    /// an uninstall that takes them along. Only folders named after the app and not reached
    /// through a link; none for a portable copy, whose folders are its own.
    pub fn users_folders(&self) -> Vec<PathBuf> {
        if self.portable {
            return Vec::new();
        }
        let ours = |p: &&PathBuf| p.is_absolute() && p.file_name().is_some_and(|n| n == APP_NAME) && p.is_dir() && !crate::safefs::has_link(p);
        let mut folders: Vec<PathBuf> = Vec::new();
        for dir in [&self.config_dir, &self.data_dir].into_iter().filter(ours) {
            // config and data can be the same folder (one root for both).
            if !folders.contains(dir) {
                folders.push(dir.clone());
            }
        }
        folders
    }

    pub fn ensure(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.config_dir)?;
        std::fs::create_dir_all(&self.data_dir)?;
        std::fs::create_dir_all(&self.log_dir)?;
        std::fs::create_dir_all(&self.plugin_dir)?;
        Ok(())
    }
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

// ---------------------------------------------------------------------------
// Enums
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    En,
    Ja,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Hand {
    #[serde(alias = "Left", alias = "LEFT")]
    Left,
    #[default]
    #[serde(alias = "Right", alias = "RIGHT")]
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WristMenuAnchor {
    /// Also what a file reads from the head anchor ("hmd"), which was taken out.
    #[default]
    #[serde(alias = "hmd")]
    LeftHand,
    RightHand,
}

/// The shape of the wrist menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WristMenuStyle {
    /// A slim bar.
    #[default]
    Bar,
    /// As wide as the bar and higher.
    Tall,
    /// Higher and narrower.
    TallNarrow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ToastPosition {
    /// Above the middle of the view.
    #[default]
    Top,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    #[serde(alias = "watch")]
    WristMenu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MediaVisibility {
    #[default]
    WhenPlaying,
    Always,
    Never,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
/// How overlays open and close.
pub enum PanelAnimation {
    /// Grow out of the wrist menu and shrink back into it.
    #[default]
    #[serde(alias = "slide")]
    FromWrist,
    /// Fade while scaling slightly, in place.
    #[serde(alias = "wipe")]
    Fade,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CaptureCursor {
    #[default]
    Hidden,
    #[serde(alias = "separate")]
    Embedded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
    Trace,
}

// ---------------------------------------------------------------------------
// Capture source / panels
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CaptureSource {
    /// A display. `device` names the display itself (its device path, which carries
    /// the screen's make and model and the port it is on), so the panel keeps showing
    /// it when Windows numbers the displays anew; `index` is its place in Windows' list
    /// as last seen (the label, and how settings from before `device` was kept find it).
    Monitor {
        index: u32,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        device: String,
    },
    Window {
        hwnd: u64,
        title: String,
        process: String,
    },
    TestPattern,
}

impl Default for CaptureSource {
    fn default() -> Self {
        Self::monitor(0)
    }
}

impl CaptureSource {
    /// Display `index` (in Windows' list), not yet tied to a device.
    pub fn monitor(index: u32) -> Self {
        Self::Monitor { index, device: String::new() }
    }

    /// Whether this source refers to the display currently at `(target_index, target_device)`.
    /// Matches by `device` when both sides have one, and falls back to `index` otherwise
    /// (such as older settings that saved only the index).
    pub fn matches_monitor(&self, target_index: u32, target_device: &str) -> bool {
        match self {
            Self::Monitor { index, device } => {
                if device.is_empty() || target_device.is_empty() {
                    *index == target_index
                } else {
                    device.as_str() == target_device
                }
            }
            _ => false,
        }
    }

    pub fn short_label(&self) -> String {
        match self {
            Self::Monitor { index, .. } => format!("Display {}", index.saturating_add(1)),
            Self::Window { title, .. } => {
                if title.is_empty() {
                    "Window".into()
                } else {
                    title.clone()
                }
            }
            Self::TestPattern => "Test pattern".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CropRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Default for CropRect {
    fn default() -> Self {
        Self {
            left: 0.0,
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
        }
    }
}

impl CropRect {
    pub fn is_identity(&self) -> bool {
        self.left.abs() < 1e-4
            && self.top.abs() < 1e-4
            && self.right.abs() < 1e-4
            && self.bottom.abs() < 1e-4
    }
    pub fn clamp(&mut self) {
        self.left = fin(self.left, 0.0).clamp(0.0, 0.45);
        self.top = fin(self.top, 0.0).clamp(0.0, 0.45);
        self.right = fin(self.right, 0.0).clamp(0.0, 0.45);
        self.bottom = fin(self.bottom, 0.0).clamp(0.0, 0.45);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelConfig {
    pub id: String,
    pub title: String,
    pub source: CaptureSource,
    pub width_m: f32,
    pub distance_m: f32,
    pub offset_x_m: f32,
    pub offset_y_m: f32,
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    pub curvature: f32,
    pub opacity: f32,
    pub brightness: f32,
    pub sharpness: f32,
    pub antialias: bool,
    pub pinned: bool,
    pub locked: bool,
    pub visible: bool,
    pub show_bar: bool,
    pub crop: CropRect,
    /// When true, this panel is only shown while the dashboard is open.
    /// Optional source aspect override (w/h). 0 means derive from capture.
    pub aspect_override: f32,
    pub sort_order: u32,
    /// Pose relative to the deck anchor once the panel has been placed by hand
    /// (position xyz + rotation quaternion xyzw). None = default placement
    /// from distance/offset/yaw/pitch.
    pub local_pose: Option<[f32; 7]>,
    /// Opened by a plugin for this run only: not saved in config.toml or profiles.
    #[serde(skip)]
    pub temporary: bool,
}

impl Default for PanelConfig {
    fn default() -> Self {
        Self {
            id: "primary".into(),
            title: "Primary Monitor".into(),
            source: CaptureSource::monitor(0),
            width_m: 1.2,
            distance_m: 1.4,
            offset_x_m: 0.0,
            offset_y_m: 0.0,
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            curvature: 0.0,
            opacity: 1.0,
            brightness: 1.0,
            sharpness: 0.35,
            antialias: true,
            pinned: false,
            locked: false,
            visible: true,
            show_bar: true,
            crop: CropRect::default(),
            aspect_override: 0.0,
            sort_order: 0,
            local_pose: None,
            temporary: false,
        }
    }
}

impl PanelConfig {

    pub fn sanitize(&mut self) {
        let d = PanelConfig::default();
        self.width_m = fin(self.width_m, d.width_m).clamp(PANEL_WIDTH_M.0, PANEL_WIDTH_M.1);
        self.distance_m = fin(self.distance_m, d.distance_m).clamp(0.35, 8.0);
        self.offset_x_m = fin(self.offset_x_m, d.offset_x_m).clamp(-3.0, 3.0);
        self.offset_y_m = fin(self.offset_y_m, d.offset_y_m).clamp(-2.0, 2.0);
        self.yaw_deg = fin(self.yaw_deg, d.yaw_deg).clamp(-180.0, 180.0);
        self.pitch_deg = fin(self.pitch_deg, d.pitch_deg).clamp(-80.0, 80.0);
        self.curvature = fin(self.curvature, d.curvature).clamp(0.0, PANEL_CURVE);
        self.opacity = fin(self.opacity, d.opacity).clamp(0.05, 1.0);
        self.brightness = fin(self.brightness, d.brightness).clamp(0.2, 2.0);
        self.sharpness = fin(self.sharpness, d.sharpness).clamp(0.0, 1.0);
        self.crop.clamp();
        // 0 = from the capture; otherwise a width/height ratio.
        if !(self.aspect_override.is_finite() && (0.05..=20.0).contains(&self.aspect_override)) {
            self.aspect_override = 0.0;
        }
        if self.local_pose.is_some_and(|p| p.iter().any(|v| !v.is_finite())) {
            self.local_pose = None;
        }
        if self.title.is_empty() {
            self.title = self.source.short_label();
        }
        if self.id.is_empty() {
            self.id = format!(
                "panel-{:x}",
                crate::util::Rng::new(
                    std::time::UNIX_EPOCH
                        .elapsed()
                        .map(|d| d.as_nanos() as u64)
                        .unwrap_or(1)
                )
                .next_u64()
            );
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct NewPanelDefaults {
    pub width_m: f32,
    pub distance_m: f32,
    pub curvature: f32,
    pub opacity: f32,
    pub brightness: f32,
    pub sharpness: f32,
    pub show_bar: bool,
    pub antialias: bool,
}

impl Default for NewPanelDefaults {
    fn default() -> Self {
        Self {
            width_m: 1.2,
            distance_m: 1.4,
            curvature: 0.0,
            opacity: 1.0,
            brightness: 1.0,
            sharpness: 0.35,
            show_bar: true,
            antialias: true,
        }
    }
}

impl NewPanelDefaults {
    pub fn apply(&self, panel: &mut PanelConfig) {
        panel.width_m = self.width_m;
        panel.distance_m = self.distance_m;
        panel.curvature = self.curvature;
        panel.opacity = self.opacity;
        panel.brightness = self.brightness;
        panel.sharpness = self.sharpness;
        panel.show_bar = self.show_bar;
        panel.antialias = self.antialias;
    }
}

// ---------------------------------------------------------------------------
// Sections
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    pub language: Language,
    pub start_with_steamvr: bool,
    /// The icon and the name for a moment when SteamVR starts.
    pub show_splash: bool,
    pub minimize_to_tray: bool,
    pub close_to_tray: bool,
    /// Run elevated (through a Task Scheduler task) so admin windows take input,
    /// and UAC prompts can be answered in VR (through the UAC helper).
    pub run_as_admin: bool,
    pub write_logs: bool,
    pub log_level: LogLevel,
    pub auto_update: crate::update::Mode,
    /// Look for an update at Windows sign-in too, without staying (asprena-app/src/update.rs).
    pub check_at_sign_in: bool,
    /// Open what changed the first time a new version runs.
    pub show_changelog: bool,
    /// None until the first start, which sets the channel of the version that runs.
    pub update_channel: Option<crate::update::Channel>,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            language: Language::En,
            start_with_steamvr: true,
            show_splash: true,
            minimize_to_tray: true,
            close_to_tray: true,
            run_as_admin: false,
            write_logs: true,
            log_level: LogLevel::Info,
            auto_update: Default::default(),
            check_at_sign_in: false,
            show_changelog: true,
            update_channel: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
/// Older configs also have `wallpaper_parallax` and `wallpaper_parallax_strength` (not in
/// v1); they are ignored.
pub struct AppearanceConfig {
    pub theme: ThemeMode,
    pub accent: Accent,
    pub dynamic_accent: bool,
    pub overall_opacity: f32,
    pub ui_scale: f32,
    pub render_scale: f32,
    pub motion_speed: f32,
    pub open_animation: PanelAnimation,
    pub wallpaper: String,
    pub wallpaper_dim: f32,
    pub wallpaper_zoom: f32,
    /// Which part of the wallpaper shows when it is cropped: 0 = left / top edge,
    /// 0.5 = centre, 1 = right / bottom edge.
    pub wallpaper_x: f32,
    pub wallpaper_y: f32,
    /// Before 2026-12-24 a setting of its own; now it is `open_animation = "none"`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reduce_motion: bool,
    /// Size of all text in the settings, wrist menu and notifications.
    pub text_size: TextSize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TextSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl TextSize {
    pub fn factor(self) -> f32 {
        match self {
            // Medium is the standard size (14 pt body text).
            TextSize::Small => 0.92,
            TextSize::Medium => 1.0,
            TextSize::Large => 1.12,
        }
    }
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            accent: Accent::default(),
            dynamic_accent: false,
            overall_opacity: 1.0,
            ui_scale: 1.0,
            render_scale: 1.15,
            motion_speed: 1.0,
            open_animation: PanelAnimation::FromWrist,
            wallpaper: String::new(),
            wallpaper_dim: 0.0,
            wallpaper_zoom: 1.0,
            wallpaper_x: 0.5,
            wallpaper_y: 0.5,
            reduce_motion: false,
            text_size: TextSize::Medium,
        }
    }
}

/// As many panels as anyone can keep apart; more only cost memory. This
/// caps adding panels (the UI and plugins); `Config::sanitize` keeps up
/// to twice as many, so a hand-edited config holding more -- and the
/// temporary panels that sit on top of the user's own -- are not
/// silently dropped on load or save.
pub const MAX_PANELS: usize = 16;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureConfig {
    pub use_wgc: bool,
    pub target_fps: u32,
    pub capture_cursor: CaptureCursor,
    pub include_own_windows: bool,
    pub test_pattern: bool,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            use_wgc: true,
            // Half of a 60 Hz screen, so that every picture stays equally long. More costs more GPU time.
            target_fps: 30,
            capture_cursor: CaptureCursor::Hidden,
            include_own_windows: false,
            test_pattern: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Gestures {
    pub double_tap_toggle_all: bool,
    pub x_stick_keyboard: bool,
    pub held_stick_distance: bool,
    pub held_stick_size: bool,
    pub grip_twice_to_hold: bool,
    pub other_hand_pin: bool,
    pub other_hand_lock: bool,
    pub other_hand_delete: bool,
    pub touch_right_click: bool,
}

impl Default for Gestures {
    fn default() -> Self {
        Self {
            double_tap_toggle_all: true,
            x_stick_keyboard: true,
            held_stick_distance: true,
            held_stick_size: true,
            grip_twice_to_hold: true,
            other_hand_pin: true,
            other_hand_lock: true,
            other_hand_delete: false, // easy to do by accident, and not undone
            touch_right_click: true,
        }
    }
}

impl InputConfig {
    /// Thumbstick deadzone. Fixed (not a setting); an old `deadzone` value in
    /// a saved config is ignored.
    pub const STICK_DEADZONE: f32 = 0.15;
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct InputConfig {
    pub pointer_smoothing: f32,
    pub scroll_speed: f32,
    pub scroll_invert: bool,
    pub vibration_strength: f32,
    pub double_press_ms: u64,
    pub remove_hold_ms: u64,
    pub gestures: Gestures,
    /// Double X brings everything back in front of where the user is
    /// looking now (also when lying down), instead of where it was.
    pub summon_to_view: bool,
    /// Head pitch (degrees from level) at which things summoned or
    /// following the view turn to face straight up or down (lying on the
    /// back or face down). They turn back 10 degrees below it.
    pub lying_angle_deg: f32,
    /// What Asprena uses of the controllers does not reach the VR game. SteamVR has to allow it
    /// too ("Enable global input from overlays").
    pub keep_from_game: bool,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            pointer_smoothing: 0.25,
            scroll_speed: 1.35,
            scroll_invert: false,
            vibration_strength: 0.6,
            double_press_ms: 320,
            remove_hold_ms: 900,
            gestures: Gestures::default(),
            summon_to_view: true,
            lying_angle_deg: 45.0,
            keep_from_game: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
/// Older configs also have `default_mode`, `show_draft` and `show_suggestions` (the
/// keyboards before v1); they are ignored.
pub struct KeyboardConfig {
    pub curvature: f32,
    pub opacity: f32,
    /// It cannot be grabbed.
    pub locked: bool,
    pub width_m: f32,
    pub distance_m: f32,
    pub key_vibration: bool,
    pub keypress_sound: bool,
    pub sound_volume: f32,
    /// Key labels of the PC keyboard.
    pub pc_layout: crate::pc_keyboard::PcLayout,
    /// PC keyboard size (compact, with navigation keys, with number pad).
    pub pc_size: crate::pc_keyboard::PcSize,
}

impl Default for KeyboardConfig {
    fn default() -> Self {
        Self {
            curvature: 0.0,
            opacity: 1.0,
            locked: false,
            width_m: 0.75,
            distance_m: 0.55,
            key_vibration: true,
            keypress_sound: true,
            sound_volume: 0.4,
            pc_layout: crate::pc_keyboard::PcLayout::Auto,
            pc_size: crate::pc_keyboard::PcSize::Compact,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct WristMenuConfig {
    pub enabled: bool,
    pub anchor: WristMenuAnchor,
    pub style: WristMenuStyle,
    /// Width of the bar; the other styles are drawn to the same scale.
    pub width_m: f32,
    pub always_show_dock: bool,
    pub show_media: MediaVisibility,
    pub show_notifications: bool,
    pub opacity: f32,
    pub clock_24h: bool,
    pub show_seconds: bool,
    pub show_date: bool,
    pub show_battery: bool,
    pub max_notifications: usize,
    /// Nobody moved it: it sits where the controller in use wants it.
    pub auto_place: bool,
    pub offset_m: [f32; 3],
    pub rotation_deg: [f32; 3],
}

impl Default for WristMenuConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            anchor: WristMenuAnchor::LeftHand,
            style: WristMenuStyle::Bar,
            width_m: 0.15,
            always_show_dock: false,
            show_media: MediaVisibility::WhenPlaying,
            show_notifications: true,
            opacity: 0.96,
            clock_24h: true,
            show_seconds: true,
            show_date: true,
            show_battery: true,
            max_notifications: 12,
            auto_place: true,
            offset_m: crate::wrist_place::FITTED.0,
            rotation_deg: crate::wrist_place::FITTED.1,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationConfig {
    pub enabled: bool,
    pub popup_seconds: f32,
    pub toast_position: ToastPosition,
    pub history_seconds: f32,
    pub sound: bool,
    pub volume: f32,
    pub max_history: usize,
    pub listen_desktop: bool,
}

impl Default for NotificationConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            popup_seconds: 5.0,
            toast_position: ToastPosition::Top,
            history_seconds: 1800.0,
            sound: true,
            volume: 0.3,
            max_history: 64,
            listen_desktop: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PerformanceConfig {
    pub target_fps: u32,
    pub collect_cpu: bool,
    pub collect_gpu: bool,
}

impl Default for PerformanceConfig {
    fn default() -> Self {
        Self {
            target_fps: 90,
            collect_cpu: true,
            collect_gpu: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginsConfig {
    pub enabled: bool,
    /// Asprena-style plugins run unless listed here.
    pub disabled: Vec<String>,
    /// Those that come with Asprena run only when listed here.
    pub added: Vec<String>,
}

impl PluginsConfig {
    /// The ids of the plugins that are not to run.
    pub fn off(&self) -> Vec<String> {
        let shipped = crate::install::SHIPPED_PLUGINS.iter().map(|(id, _)| id.to_string());
        self.disabled.iter().cloned().chain(shipped.filter(|id| !self.added.contains(id) && !self.disabled.contains(id))).collect()
    }

    pub fn set(&mut self, id: &str, on: bool) {
        self.disabled.retain(|x| x != id);
        self.added.retain(|x| x != id);
        let shipped = crate::install::SHIPPED_PLUGINS.iter().any(|(s, _)| *s == id);
        match (on, shipped) {
            (true, true) => self.added.push(id.to_string()),
            (false, false) => self.disabled.push(id.to_string()),
            _ => {}
        }
    }
}

impl Default for PluginsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            disabled: Vec::new(),
            added: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Profiles
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileSnapshot {
    pub panels: Vec<PanelConfig>,
    pub new_panel: NewPanelDefaults,
    pub appearance: AppearanceConfig,
    pub input: InputConfig,
    pub keyboard: KeyboardConfig,
    #[serde(alias = "watch")]
    pub wrist_menu: WristMenuConfig,
}

impl Default for ProfileSnapshot {
    fn default() -> Self {
        Self {
            panels: vec![PanelConfig::default()],
            new_panel: NewPanelDefaults::default(),
            appearance: AppearanceConfig::default(),
            input: InputConfig::default(),
            keyboard: KeyboardConfig::default(),
            wrist_menu: WristMenuConfig::default(),
        }
    }
}

impl ProfileSnapshot {
    pub fn capture(cfg: &Config) -> Self {
        Self {
            panels: cfg.panels.iter().filter(|p| !p.temporary).cloned().collect(),
            new_panel: cfg.new_panel.clone(),
            appearance: cfg.appearance.clone(),
            input: cfg.input.clone(),
            keyboard: cfg.keyboard.clone(),
            wrist_menu: cfg.wrist_menu.clone(),
        }
    }

    pub fn apply(&self, cfg: &mut Config) {
        // Panels a plugin opened for this run stay.
        let keep: Vec<PanelConfig> = cfg.panels.iter().filter(|p| p.temporary).cloned().collect();
        cfg.panels = self.panels.clone();
        cfg.panels.extend(keep);
        cfg.new_panel = self.new_panel.clone();
        cfg.appearance = self.appearance.clone();
        cfg.input = self.input.clone();
        cfg.keyboard = self.keyboard.clone();
        cfg.wrist_menu = self.wrist_menu.clone();
    }
}

/// `v`, or `default` when `v` is NaN or infinite (TOML can hold both, and
/// `clamp` lets NaN through).
fn fin(v: f32, default: f32) -> f32 {
    if v.is_finite() { v } else { default }
}

impl ProfileSnapshot {
    /// Brings an imported profile's values into range, as `Config::sanitize` does.
    pub fn sanitize(&mut self) {
        // Temporary panels are not part of a profile; drop them before
        // they can consume the visible/truncate/sort_order accounting in
        // Config::sanitize and then vanish in capture, leaving e.g. every
        // saved panel invisible.
        self.panels.retain(|p| !p.temporary);
        let mut cfg = Config::default();
        self.apply(&mut cfg);
        cfg.sanitize();
        *self = Self::capture(&cfg);
    }
}

// ---------------------------------------------------------------------------
// Root config
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub active_profile: String,
    pub profiles: BTreeMap<String, ProfileSnapshot>,
    pub general: GeneralConfig,
    pub appearance: AppearanceConfig,
    pub capture: CaptureConfig,
    pub new_panel: NewPanelDefaults,
    pub panels: Vec<PanelConfig>,
    pub input: InputConfig,
    pub keyboard: KeyboardConfig,
    #[serde(alias = "watch")]
    pub wrist_menu: WristMenuConfig,
    pub notifications: NotificationConfig,
    pub performance: PerformanceConfig,
    pub plugins: PluginsConfig,
    pub tutorial_done: bool,
    /// The notice of a copy that is not installed was put away, for good.
    pub install_notice_closed: bool,
    /// The version whose changes were shown last.
    pub changelog_seen: String,
    pub last_hmd_transform: Option<[f32; 12]>,
    /// World (standing space) pose that panels are placed relative to. Set on
    /// first start and by Recenter. Position xyz + yaw-only quaternion xyzw.
    pub deck_anchor: Option<[f32; 7]>,
    /// Keyboard and settings poses relative to the deck anchor, kept where the
    /// user last put them (they move with the deck on Recenter).
    pub keyboard_pose: Option<[f32; 7]>,
    pub settings_width_m: f32,
    /// Whether the keyboard was open, so it comes back after a restart
    /// (with the deck, which always starts hidden).
    pub keyboard_open: bool,
}

impl Default for Config {
    fn default() -> Self {
        let mut panels = vec![PanelConfig::default()];
        panels[0].source = CaptureSource::monitor(0);
        let mut profiles = BTreeMap::new();
        profiles.insert(
            "Default".to_string(),
            ProfileSnapshot {
                panels: panels.clone(),
                ..ProfileSnapshot::default()
            },
        );
        Self {
            version: CONFIG_VERSION,
            active_profile: "Default".into(),
            profiles,
            general: GeneralConfig::default(),
            appearance: AppearanceConfig::default(),
            capture: CaptureConfig::default(),
            new_panel: NewPanelDefaults::default(),
            panels,
            input: InputConfig::default(),
            keyboard: KeyboardConfig::default(),
            wrist_menu: WristMenuConfig::default(),
            notifications: NotificationConfig::default(),
            performance: PerformanceConfig::default(),
            plugins: PluginsConfig::default(),
            tutorial_done: false,
            install_notice_closed: false,
            changelog_seen: String::new(),
            last_hmd_transform: None,
            deck_anchor: None,
            keyboard_pose: None,
            settings_width_m: 1.0,
            keyboard_open: false,
        }
    }
}

impl Config {
    /// Upgrades values that were defaults in older versions and turned out
    /// wrong. Only values still at the old default are touched.
    pub fn migrate(&mut self) {
        if self.version < 4 {
            let fix_keyboard = |k: &mut KeyboardConfig| {
                if (k.curvature - 0.22).abs() < 0.001 {
                    k.curvature = 0.0;
                }
            };
            let fix_wrist_menu = |w: &mut WristMenuConfig| {
                let old_t = [0.0, 0.055, 0.045];
                let old_r = [62.0, 0.0, 0.0];
                let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.001);
                if near(w.offset_m, old_t) && near(w.rotation_deg, old_r) {
                    let d = WristMenuConfig::default();
                    w.offset_m = d.offset_m;
                    w.rotation_deg = d.rotation_deg;
                }
            };
            // Panels used to start pinned, which kept them on screen when
            // everything was hidden (double X).
            for p in &mut self.panels {
                p.pinned = false;
            }
            fix_keyboard(&mut self.keyboard);
            fix_wrist_menu(&mut self.wrist_menu);
            for prof in self.profiles.values_mut() {
                for p in &mut prof.panels {
                    p.pinned = false;
                }
                fix_keyboard(&mut prof.keyboard);
                fix_wrist_menu(&mut prof.wrist_menu);
            }
        }
        if self.version < 5 {
            // v4 wrist menu was upside down and large; v4 capture ran at 60 fps.
            let fix_wrist_menu = |w: &mut WristMenuConfig| {
                if (w.rotation_deg[1] + 90.0).abs() < 0.01 && w.rotation_deg[2].abs() < 0.01 {
                    w.rotation_deg[2] = 180.0;
                }
                if (w.width_m - 0.34).abs() < 0.001 {
                    w.width_m = WristMenuConfig::default().width_m;
                }
            };
            fix_wrist_menu(&mut self.wrist_menu);
            if self.capture.target_fps == 60 {
                self.capture.target_fps = 24;
            }
            for prof in self.profiles.values_mut() {
                fix_wrist_menu(&mut prof.wrist_menu);
            }
        }
        if self.version < 6 {
            // The animation choice did nothing before v6; start everyone on
            // the new default.
            self.appearance.open_animation = PanelAnimation::default();
            // The toast position did nothing before v6 (toasts sat at the top
            // middle); keep them there.
            self.notifications.toast_position = ToastPosition::Top;
            for prof in self.profiles.values_mut() {
                prof.appearance.open_animation = PanelAnimation::default();
            }
        }
        if self.version < 7 {
            // Places set by hand stay; the default of before, and the place that became
            // the default, follow the controller from now on.
            let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.001);
            let defaults = [([-0.025, 0.01, 0.092], [0.0, -115.0, -155.0]), ([-0.06, 0.0, 0.12], [13.0, -103.0, -138.0]), crate::wrist_place::FITTED];
            for w in std::iter::once(&mut self.wrist_menu).chain(self.profiles.values_mut().map(|p| &mut p.wrist_menu)) {
                w.auto_place = defaults.iter().any(|d| near(w.offset_m, d.0) && near(w.rotation_deg, d.1));
            }
        }
    }

    pub fn sanitize(&mut self) {
        let d = Config::default();
        self.version = CONFIG_VERSION;
        if self.panels.is_empty() {
            self.panels.push(PanelConfig::default());
        }
        // Twice MAX_PANELS: headroom for hand-edited configs and for the
        // temporary panels (plugin/UAC) added on top of the user's own.
        // Cutting at MAX_PANELS here would silently lose settings.
        self.panels.truncate(2 * MAX_PANELS);
        dedupe_panel_ids(&mut self.panels);
        for profile in self.profiles.values_mut() {
            dedupe_panel_ids(&mut profile.panels);
        }
        for (i, p) in self.panels.iter_mut().enumerate() {
            p.sanitize();
            if p.sort_order == 0 {
                p.sort_order = i as u32;
            }
        }
        if self.panels.iter().filter(|p| p.visible).count() == 0 {
            if let Some(p) = self.panels.first_mut() {
                p.visible = true;
            }
        }
        self.new_panel.width_m = fin(self.new_panel.width_m, d.new_panel.width_m).clamp(PANEL_WIDTH_M.0, PANEL_WIDTH_M.1);
        self.new_panel.distance_m = fin(self.new_panel.distance_m, d.new_panel.distance_m).clamp(0.35, 8.0);
        self.new_panel.curvature = fin(self.new_panel.curvature, d.new_panel.curvature).clamp(0.0, PANEL_CURVE);
        self.new_panel.opacity = fin(self.new_panel.opacity, d.new_panel.opacity).clamp(0.05, 1.0);
        self.new_panel.brightness = fin(self.new_panel.brightness, d.new_panel.brightness).clamp(0.2, 2.0);
        self.new_panel.sharpness = fin(self.new_panel.sharpness, d.new_panel.sharpness).clamp(0.0, 1.0);
        self.appearance.overall_opacity = fin(self.appearance.overall_opacity, d.appearance.overall_opacity).clamp(0.05, 1.0);
        self.appearance.ui_scale = fin(self.appearance.ui_scale, d.appearance.ui_scale).clamp(0.5, 3.0);
        self.appearance.render_scale = fin(self.appearance.render_scale, d.appearance.render_scale).clamp(0.5, 2.0);
        self.capture.target_fps = self.capture.target_fps.clamp(5, 144);
        self.input.lying_angle_deg = fin(self.input.lying_angle_deg, d.input.lying_angle_deg).clamp(30.0, 85.0);
        self.performance.target_fps = self.performance.target_fps.clamp(30, 144);
        self.input.vibration_strength = fin(self.input.vibration_strength, d.input.vibration_strength).clamp(0.0, 1.0);
        self.input.scroll_speed = fin(self.input.scroll_speed, d.input.scroll_speed).clamp(0.1, 6.0);
        self.input.pointer_smoothing = fin(self.input.pointer_smoothing, d.input.pointer_smoothing).clamp(0.0, 1.0);
        self.keyboard.curvature = fin(self.keyboard.curvature, d.keyboard.curvature).clamp(0.0, KEYBOARD_CURVE);
        self.keyboard.opacity = fin(self.keyboard.opacity, d.keyboard.opacity).clamp(0.05, 1.0);
        self.keyboard.width_m = fin(self.keyboard.width_m, d.keyboard.width_m).clamp(KEYBOARD_WIDTH_M.0, KEYBOARD_WIDTH_M.1);
        self.keyboard.distance_m = fin(self.keyboard.distance_m, d.keyboard.distance_m).clamp(0.2, 2.0);
        self.keyboard.sound_volume = fin(self.keyboard.sound_volume, d.keyboard.sound_volume).clamp(0.0, 1.0);
        self.wrist_menu.width_m = fin(self.wrist_menu.width_m, d.wrist_menu.width_m).clamp(WRIST_WIDTH_M.0, WRIST_WIDTH_M.1);
        self.wrist_menu.opacity = fin(self.wrist_menu.opacity, d.wrist_menu.opacity).clamp(0.0, 1.0);
        for (v, dv) in self.wrist_menu.offset_m.iter_mut().zip(d.wrist_menu.offset_m) {
            *v = fin(*v, dv);
        }
        for (v, dv) in self.wrist_menu.rotation_deg.iter_mut().zip(d.wrist_menu.rotation_deg) {
            *v = fin(*v, dv);
        }
        self.wrist_menu.max_notifications = self.wrist_menu.max_notifications.clamp(1, 64);
        self.notifications.popup_seconds =
            fin(self.notifications.popup_seconds, d.notifications.popup_seconds).clamp(1.0, 60.0);
        self.notifications.max_history = self.notifications.max_history.clamp(1, 256);
        self.notifications.volume = fin(self.notifications.volume, d.notifications.volume).clamp(0.0, 1.0);
        self.notifications.history_seconds =
            fin(self.notifications.history_seconds, d.notifications.history_seconds).max(0.0);
        self.settings_width_m = fin(self.settings_width_m, d.settings_width_m);
        if self.settings_width_m <= 0.0 {
            self.settings_width_m = d.settings_width_m;
        }
        self.settings_width_m = self.settings_width_m.clamp(SETTINGS_WIDTH_M.0, SETTINGS_WIDTH_M.1);
        // A pose with a non-finite component is no pose (as panel local_pose).
        if self.deck_anchor.is_some_and(|p| p.iter().any(|v| !v.is_finite())) {
            self.deck_anchor = None;
        }
        if self.keyboard_pose.is_some_and(|p| p.iter().any(|v| !v.is_finite())) {
            self.keyboard_pose = None;
        }
        if self.last_hmd_transform.is_some_and(|p| p.iter().any(|v| !v.is_finite())) {
            self.last_hmd_transform = None;
        }
        self.appearance.motion_speed = fin(self.appearance.motion_speed, d.appearance.motion_speed).clamp(0.25, 4.0);
        self.appearance.wallpaper_dim = fin(self.appearance.wallpaper_dim, d.appearance.wallpaper_dim).clamp(0.0, 0.95);
        self.appearance.wallpaper_zoom = fin(self.appearance.wallpaper_zoom, d.appearance.wallpaper_zoom).clamp(1.0, 4.0);
        self.appearance.wallpaper_x = fin(self.appearance.wallpaper_x, 0.5).clamp(0.0, 1.0);
        for a in std::iter::once(&mut self.appearance).chain(self.profiles.values_mut().map(|p| &mut p.appearance)) {
            if std::mem::take(&mut a.reduce_motion) {
                a.open_animation = PanelAnimation::None;
            }
        }
        self.appearance.wallpaper_y = fin(self.appearance.wallpaper_y, 0.5).clamp(0.0, 1.0);
        // Last, so the snapshot stored for a missing active profile holds
        // the sanitised values above, not the raw ones it arrived with.
        if !self.profiles.contains_key(&self.active_profile) {
            self.profiles
                .insert(self.active_profile.clone(), ProfileSnapshot::capture(self));
        }
    }

    /// Volume (0–1) of one built-in sound effect, from its own setting: the
    /// notification sound follows the notification volume, the key sound the
    /// keyboard volume. 0 when that effect's sound is switched off. Other names
    /// (a plugin's own sound files) count as notification sounds.
    pub fn effect_volume(&self, effect: &str) -> f32 {
        let v = match effect {
            "keyboard_type" | "key_press" | "keypress" => {
                if self.keyboard.keypress_sound {
                    self.keyboard.sound_volume
                } else {
                    0.0
                }
            }
            _ => {
                if self.notifications.sound && self.notifications.enabled {
                    self.notifications.volume
                } else {
                    0.0
                }
            }
        };
        // clamp lets NaN through; the volume is 0-1, so NaN is silence.
        if v.is_nan() {
            0.0
        } else {
            v.clamp(0.0, 1.0)
        }
    }

    pub fn panel(&self, id: &str) -> Option<&PanelConfig> {
        self.panels.iter().find(|p| p.id == id)
    }

    pub fn panel_mut(&mut self, id: &str) -> Option<&mut PanelConfig> {
        self.panels.iter_mut().find(|p| p.id == id)
    }

    pub fn switch_profile(&mut self, name: &str) -> bool {
        if name == self.active_profile {
            return true;
        }
        if !self.profiles.contains_key(name) {
            return false;
        }
        let current = ProfileSnapshot::capture(self);
        self.profiles.insert(self.active_profile.clone(), current);
        let snapshot = self.profiles.get(name).cloned().unwrap_or_default();
        snapshot.apply(self);
        self.active_profile = name.to_string();
        self.sanitize();
        true
    }

    pub fn save_profile_as(&mut self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        // As switch_profile does: the profile being left keeps the edits
        // made under it, instead of reverting to its stored snapshot.
        if name != self.active_profile {
            let current = ProfileSnapshot::capture(self);
            self.profiles.insert(self.active_profile.clone(), current);
        }
        let snapshot = ProfileSnapshot::capture(self);
        self.profiles.insert(name.to_string(), snapshot);
        self.active_profile = name.to_string();
        true
    }

    pub fn delete_profile(&mut self, name: &str) -> bool {
        if name == "Default" || !self.profiles.contains_key(name) {
            return false;
        }
        self.profiles.remove(name);
        if self.active_profile == name {
            self.active_profile = "Default".into();
            if let Some(snapshot) = self.profiles.get("Default").cloned() {
                snapshot.apply(self);
                // As switch_profile does: a stored Default can hold raw
                // values (only the top level is sanitised on load).
                self.sanitize();
            } else {
                // No stored Default (a hand-edited config): fall back to the
                // defaults, instead of keeping the deleted profile's settings
                // live under the Default name.
                ProfileSnapshot::default().apply(self);
                self.sanitize();
            }
        }
        true
    }

    /// Writes the current settings as a profile file `<dir>/<profile>.toml`
    /// (to keep or share), and returns its path.
    ///
    /// Re-exporting the same profile overwrites the same file, changed or
    /// not: numbered copies (`a_b (2).toml`, ...) only pile up. The one
    /// refusal is another profile in this config whose name lands on the
    /// same file name (`a:b` and `a?b` both become `a_b`; judged after
    /// `file_safe` and truncation, case-insensitively as on Windows):
    /// overwriting would silently replace that profile's export, so the
    /// export is refused instead of numbered.
    /// `reject_linked` is passed while elevated (safefs.rs): an export
    /// folder reached through a junction is then refused, not followed.
    pub fn export_profile(&self, dir: &Path, reject_linked: bool) -> Result<PathBuf, String> {
        let stem = truncate_file_stem(&file_safe(&self.active_profile));
        let folded = stem.to_lowercase();
        let clash = self
            .profiles
            .keys()
            .filter(|name| name.as_str() != self.active_profile)
            .find(|name| truncate_file_stem(&file_safe(name)).to_lowercase() == folded);
        if let Some(other) = clash {
            return Err(format!(
                "profile \"{other}\" would be written to the same file ({stem}.toml); rename one of them first"
            ));
        }
        let snapshot = ProfileSnapshot::capture(self);
        let text = toml::to_string_pretty(&snapshot).map_err(|e| e.to_string())?;
        crate::safefs::create_dir_all_guarded(dir, reject_linked).map_err(|e| e.to_string())?;
        let path = dir.join(format!("{stem}.toml"));
        crate::safefs::write_replace_guarded(&path, text.as_bytes(), reject_linked)
            .map_err(|e| e.to_string())?;
        Ok(path)
    }

    /// Adds a profile from a file written by `export_profile`, named after
    /// the file (made unique). Returns the new profile's name.
    pub fn import_profile(&mut self, path: &Path) -> Result<String, String> {
        // A profile file is a few KB of settings; refuse anything far
        // bigger instead of reading it all in. Reading one byte past the
        // limit tells "at the limit" from "over it" without trusting the
        // file's stated size.
        const MAX_PROFILE_BYTES: u64 = 1024 * 1024;
        use std::io::Read;
        let mut text = String::new();
        std::fs::File::open(path)
            .and_then(|f| f.take(MAX_PROFILE_BYTES + 1).read_to_string(&mut text))
            .map_err(|e| e.to_string())?;
        if text.len() as u64 > MAX_PROFILE_BYTES {
            return Err(format!("profile file is larger than {} MiB", MAX_PROFILE_BYTES / (1024 * 1024)));
        }
        let mut snapshot: ProfileSnapshot = toml::from_str(&text).map_err(|e| e.to_string())?;
        snapshot.sanitize();
        // Trimmed, as save_profile_as trims: "  Foo  .toml" imports as
        // "Foo", so it can be saved under the same name again.
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Imported".into());
        let mut name = stem.clone();
        let mut n = 2;
        // The active name counts as taken even when it is not in the map:
        // importing under it would never apply (switching to the active
        // name is a no-op) and would be overwritten on the next switch.
        while self.profiles.contains_key(&name) || name == self.active_profile {
            name = format!("{stem} ({n})");
            n += 1;
        }
        self.profiles.insert(name.clone(), snapshot);
        Ok(name)
    }

    pub fn new_profile_name(&self) -> String {
        // No cap: a fallback name that already exists would be silently
        // overwritten by save_profile_as.
        let mut i = 1u64;
        loop {
            let name = format!("Profile {i}");
            if !self.profiles.contains_key(&name) {
                return name;
            }
            i += 1;
        }
    }
}

// ---------------------------------------------------------------------------
// Salvage: reading a damaged config item by item
// ---------------------------------------------------------------------------

/// A config read from text, with the items that had to fall back to
/// their defaults (empty when the file read cleanly).
struct LoadedConfig {
    cfg: Config,
    version: u32,
    dropped: Vec<String>,
}

/// Reads config text as far as it can be read, in this order of
/// strictness: an empty file or one without `version` is damaged, not a
/// config full of defaults; a newer version is only read whole (D2:
/// unknown settings must not be dropped item by item); a file that is
/// TOML but has items of the wrong type or unknown choices keeps every
/// item that does read, and only the unreadable ones fall back to their
/// defaults. Err means the text is not usable as a config at all
/// (syntax error, empty, no version), and the caller tries the next
/// copy (backup, then last-good).
/// Why config text is not usable at all. `newer_unreadable` is a file
/// from a newer version that this build cannot read whole: it is not
/// damaged, so it is neither salvaged nor moved aside (D2) -- the
/// caller leaves it where it is and holds saves.
struct ConfigTextError {
    message: String,
    newer_unreadable: bool,
}

impl From<String> for ConfigTextError {
    fn from(message: String) -> Self {
        Self { message, newer_unreadable: false }
    }
}

fn parse_config_text(text: &str) -> Result<LoadedConfig, ConfigTextError> {
    if text.trim().is_empty() {
        return Err("the file is empty".to_string().into());
    }
    // One text parse: the table settles syntax and version first (a
    // missing version must not read as the struct default), then the
    // config is deserialized from that same table instead of parsing
    // the text a second time on every startup and save.
    let table: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    let Some(version) = table.get("version") else {
        return Err("the file has no version".to_string().into());
    };
    let Some(version) = version
        .as_integer()
        .and_then(|v| u32::try_from(v).ok())
    else {
        return Err("the version is not a number".to_string().into());
    };
    let whole = Config::deserialize(toml::Value::Table(table.clone()));
    if version > CONFIG_VERSION {
        // Newer than this build: read whole or not at all (D2).
        return match whole {
            Ok(cfg) => Ok(LoadedConfig { cfg, version, dropped: Vec::new() }),
            Err(e) => Err(ConfigTextError {
                message: e.to_string(),
                newer_unreadable: true,
            }),
        };
    }
    match whole {
        Ok(cfg) => Ok(LoadedConfig { cfg, version, dropped: Vec::new() }),
        Err(strict_err) => {
            let (cfg, dropped) = salvage_config(&table, version);
            if dropped.is_empty() {
                // Nothing was found to drop, yet the whole did not read:
                // do not pretend it was salvaged.
                Err(strict_err.to_string().into())
            } else {
                Ok(LoadedConfig { cfg, version, dropped })
            }
        }
    }
}

fn join_path(path: &str, field: &str) -> String {
    if path.is_empty() {
        field.to_string()
    } else {
        format!("{path}.{field}")
    }
}

/// Fills `$out`'s named fields from a TOML table, one by one: a field
/// whose value does not read as its type keeps its default and is named
/// in `$dropped`. Fields not in the table keep their defaults, and keys
/// the config does not know are ignored (old settings), as serde does.
macro_rules! salvage_fields {
    ($out:expr, $table:expr, $path:expr, $dropped:expr, $($field:ident),+ $(,)?) => {{
        $(
            if let Some(value) = $table.get(stringify!($field)) {
                match value.clone().try_into() {
                    Ok(read) => $out.$field = read,
                    Err(_) => $dropped.push(join_path($path, stringify!($field))),
                }
            }
        )+
    }};
}

/// The table at `key` (or its old alias), for a section read field by
/// field. A section that is not a table at all is dropped whole.
fn section_table<'a>(
    table: &'a toml::Table,
    key: &str,
    alias: Option<&str>,
    path: &str,
    dropped: &mut Vec<String>,
) -> Option<&'a toml::Table> {
    let value = match (table.get(key), alias.and_then(|a| table.get(a))) {
        (Some(value), Some(_)) => {
            // Both the new name and the old alias: the new one wins.
            dropped.push(join_path(path, alias.unwrap_or_default()));
            Some(value)
        }
        (Some(value), None) => Some(value),
        (None, Some(value)) => Some(value),
        (None, None) => None,
    }?;
    match value.as_table() {
        Some(section) => Some(section),
        None => {
            dropped.push(join_path(path, key));
            None
        }
    }
}

fn salvage_panel(value: &toml::Value, path: &str, dropped: &mut Vec<String>) -> Option<PanelConfig> {
    let Some(table) = value.as_table() else {
        dropped.push(path.to_string());
        return None;
    };
    let mut panel = PanelConfig::default();
    salvage_fields!(
        panel, table, path, dropped,
        id, title, source, width_m, distance_m, offset_x_m, offset_y_m,
        yaw_deg, pitch_deg, curvature, opacity, brightness, sharpness,
        antialias, pinned, locked, visible, show_bar,
        aspect_override, sort_order, local_pose
    );
    if let Some(crop) = section_table(table, "crop", None, path, dropped) {
        let crop_path = join_path(path, "crop");
        // CropRect has no serde defaults, so a crop table missing a
        // field is why the whole file did not read: count the missing
        // fields as dropped, or the salvage would look clean and the
        // file would be discarded whole.
        for field in ["left", "top", "right", "bottom"] {
            if !crop.contains_key(field) {
                dropped.push(join_path(&crop_path, field));
            }
        }
        salvage_fields!(panel.crop, crop, &crop_path, dropped, left, top, right, bottom);
    }
    Some(panel)
}

/// Panels one by one: a panel that is not a table is dropped, a panel
/// with a bad item keeps the rest. None when `panels` itself is not a
/// list (the caller then keeps its default panels).
fn salvage_panels(
    table: &toml::Table,
    path: &str,
    dropped: &mut Vec<String>,
) -> Option<Vec<PanelConfig>> {
    let value = table.get("panels")?;
    let Some(list) = value.as_array() else {
        dropped.push(join_path(path, "panels"));
        return None;
    };
    let panels_path = join_path(path, "panels");
    Some(
        list.iter()
            .enumerate()
            .filter_map(|(i, panel)| {
                salvage_panel(panel, &format!("{panels_path}[{i}]"), dropped)
            })
            .collect(),
    )
}

fn salvage_input(table: &toml::Table, path: &str, dropped: &mut Vec<String>) -> InputConfig {
    let mut input = InputConfig::default();
    salvage_fields!(
        input, table, path, dropped,
        pointer_smoothing, scroll_speed, scroll_invert, vibration_strength,
        double_press_ms, remove_hold_ms, summon_to_view, lying_angle_deg,
        keep_from_game
    );
    if let Some(gestures) = section_table(table, "gestures", None, path, dropped) {
        let gestures_path = join_path(path, "gestures");
        salvage_fields!(
            input.gestures, gestures, &gestures_path, dropped,
            double_tap_toggle_all, x_stick_keyboard, held_stick_distance,
            held_stick_size, grip_twice_to_hold, other_hand_pin,
            other_hand_lock, other_hand_delete, touch_right_click
        );
    }
    input
}

fn salvage_appearance(
    table: &toml::Table,
    path: &str,
    dropped: &mut Vec<String>,
) -> AppearanceConfig {
    let mut appearance = AppearanceConfig::default();
    salvage_fields!(
        appearance, table, path, dropped,
        theme, accent, dynamic_accent, overall_opacity, ui_scale,
        render_scale, motion_speed, open_animation, wallpaper,
        wallpaper_dim, wallpaper_zoom, wallpaper_x, wallpaper_y,
        reduce_motion, text_size
    );
    appearance
}

fn salvage_keyboard(table: &toml::Table, path: &str, dropped: &mut Vec<String>) -> KeyboardConfig {
    let mut keyboard = KeyboardConfig::default();
    salvage_fields!(
        keyboard, table, path, dropped,
        curvature, opacity, locked, width_m, distance_m, key_vibration, keypress_sound,
        sound_volume, pc_layout, pc_size
    );
    keyboard
}

fn salvage_wrist_menu(
    table: &toml::Table,
    path: &str,
    dropped: &mut Vec<String>,
) -> WristMenuConfig {
    let mut wrist = WristMenuConfig::default();
    salvage_fields!(
        wrist, table, path, dropped,
        enabled, anchor, style, width_m, always_show_dock, show_media,
        show_notifications, opacity, clock_24h, show_seconds, show_date,
        show_battery, max_notifications, auto_place, offset_m, rotation_deg
    );
    wrist
}

fn salvage_new_panel(
    table: &toml::Table,
    path: &str,
    dropped: &mut Vec<String>,
) -> NewPanelDefaults {
    let mut new_panel = NewPanelDefaults::default();
    salvage_fields!(
        new_panel, table, path, dropped,
        width_m, distance_m, curvature, opacity, brightness, sharpness,
        show_bar, antialias
    );
    new_panel
}

/// One profile, item by item. None when the profile is not a table.
fn salvage_snapshot(
    value: &toml::Value,
    path: &str,
    dropped: &mut Vec<String>,
) -> Option<ProfileSnapshot> {
    let Some(table) = value.as_table() else {
        dropped.push(path.to_string());
        return None;
    };
    let mut snapshot = ProfileSnapshot::default();
    if let Some(panels) = salvage_panels(table, path, dropped) {
        snapshot.panels = panels;
    }
    if let Some(section) = section_table(table, "new_panel", None, path, dropped) {
        snapshot.new_panel = salvage_new_panel(section, &join_path(path, "new_panel"), dropped);
    }
    if let Some(section) = section_table(table, "appearance", None, path, dropped) {
        snapshot.appearance =
            salvage_appearance(section, &join_path(path, "appearance"), dropped);
    }
    if let Some(section) = section_table(table, "input", None, path, dropped) {
        snapshot.input = salvage_input(section, &join_path(path, "input"), dropped);
    }
    if let Some(section) = section_table(table, "keyboard", None, path, dropped) {
        snapshot.keyboard = salvage_keyboard(section, &join_path(path, "keyboard"), dropped);
    }
    if let Some(section) = section_table(table, "wrist_menu", Some("watch"), path, dropped) {
        snapshot.wrist_menu =
            salvage_wrist_menu(section, &join_path(path, "wrist_menu"), dropped);
    }
    Some(snapshot)
}

/// The whole config, item by item, starting from the defaults. Only
/// called when the file is TOML with a readable version at or below
/// this build's, but did not read whole.
/// NOTE: the salvage_* helpers list every field by hand. Adding a
/// field to a config struct means adding it to the matching helper
/// too, or a salvaged config silently defaults it (and a file broken
/// only in that field is discarded whole).
fn salvage_config(table: &toml::Table, version: u32) -> (Config, Vec<String>) {
    let mut dropped = Vec::new();
    let mut cfg = Config::default();
    cfg.version = version;
    salvage_fields!(
        cfg, table, "", &mut dropped,
        active_profile, tutorial_done, install_notice_closed, changelog_seen, last_hmd_transform, deck_anchor,
        keyboard_pose, settings_width_m, keyboard_open
    );
    if let Some(section) = section_table(table, "general", None, "", &mut dropped) {
        salvage_fields!(
            cfg.general, section, "general", &mut dropped,
            language, start_with_steamvr, show_splash, minimize_to_tray, close_to_tray,
            run_as_admin, write_logs, log_level,
            auto_update, check_at_sign_in, show_changelog, update_channel
        );
    }
    if let Some(section) = section_table(table, "appearance", None, "", &mut dropped) {
        cfg.appearance = salvage_appearance(section, "appearance", &mut dropped);
    }
    if let Some(section) = section_table(table, "capture", None, "", &mut dropped) {
        salvage_fields!(
            cfg.capture, section, "capture", &mut dropped,
            use_wgc, target_fps, capture_cursor,
            include_own_windows, test_pattern
        );
    }
    if let Some(section) = section_table(table, "new_panel", None, "", &mut dropped) {
        cfg.new_panel = salvage_new_panel(section, "new_panel", &mut dropped);
    }
    if let Some(panels) = salvage_panels(table, "", &mut dropped) {
        cfg.panels = panels;
    }
    if let Some(section) = section_table(table, "input", None, "", &mut dropped) {
        cfg.input = salvage_input(section, "input", &mut dropped);
    }
    if let Some(section) = section_table(table, "keyboard", None, "", &mut dropped) {
        cfg.keyboard = salvage_keyboard(section, "keyboard", &mut dropped);
    }
    if let Some(section) = section_table(table, "wrist_menu", Some("watch"), "", &mut dropped) {
        cfg.wrist_menu = salvage_wrist_menu(section, "wrist_menu", &mut dropped);
    }
    if let Some(section) = section_table(table, "notifications", None, "", &mut dropped) {
        salvage_fields!(
            cfg.notifications, section, "notifications", &mut dropped,
            enabled, popup_seconds, toast_position, history_seconds, sound,
            volume, max_history, listen_desktop
        );
    }
    if let Some(section) = section_table(table, "performance", None, "", &mut dropped) {
        salvage_fields!(
            cfg.performance, section, "performance", &mut dropped,
            target_fps, collect_cpu, collect_gpu
        );
    }
    if let Some(section) = section_table(table, "plugins", None, "", &mut dropped) {
        salvage_fields!(
            cfg.plugins, section, "plugins", &mut dropped,
            enabled, disabled
        );
    }
    if let Some(profiles) = section_table(table, "profiles", None, "", &mut dropped) {
        // Profiles one by one: one bad profile does not take the others
        // with it. An empty result is left for sanitize, which stores
        // the active profile.
        cfg.profiles = profiles
            .iter()
            .filter_map(|(name, value)| {
                salvage_snapshot(value, &format!("profiles.{name}"), &mut dropped)
                    .map(|snapshot| (name.clone(), snapshot))
            })
            .collect();
    }
    (cfg, dropped)
}

/// The dropped items as a short list for a warning: the first few by
/// name, the rest as a count.
fn dropped_summary(dropped: &[String]) -> String {
    const SHOWN: usize = 8;
    let mut summary = dropped[..dropped.len().min(SHOWN)].join(", ");
    if dropped.len() > SHOWN {
        summary.push_str(&format!(", and {} more", dropped.len() - SHOWN));
    }
    summary
}

// ---------------------------------------------------------------------------
// Store
// ---------------------------------------------------------------------------

/// The config file and the config in use. When to save is the caller's
/// call (the app's autosave watches its own dirty flag); the store keeps
/// no second dirty state that could disagree with it.
/// What the user should be told in VR about how this run's config was
/// loaded, when it was not simply read from config.toml. Kept structured
/// (not a finished sentence) so the app can say it short, in the config's
/// language, once VR is actually visible -- a toast at startup can expire
/// before the headset is on, and must show even with notifications off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigLoadNotice {
    /// config.toml was readable as TOML but some items were not: those
    /// items alone fell back to their defaults, the rest is in use.
    /// `dropped` names the items (for the count; details are in the log).
    Salvaged { dropped: Vec<String>, saves_held: bool },
    /// The backup copy is in use. `dropped` names any items of the
    /// backup that had to fall back to defaults; `damaged` is false
    /// when config.toml was merely missing or unreadable, so the notice
    /// does not claim damage that may not have happened.
    FromBackup { dropped: Vec<String>, saves_held: bool, damaged: bool },
    /// config.toml and the backup were both damaged; the copy from the
    /// last clean startup is in use.
    FromLastGood { dropped: Vec<String>, saves_held: bool, damaged: bool },
    /// config.toml (and any backup) was damaged; default settings are in use.
    Defaults { saves_held: bool },
    /// config.toml exists but could not be read; saves are held so the
    /// file is not replaced.
    Unreadable,
    /// config.toml is from a newer version and is left as it is (D2).
    /// Saves are held when it could not be read whole, or its aside
    /// copy could not be written.
    NewerVersion { saves_held: bool },
}

pub struct ConfigStore {
    pub paths: AppPaths,
    pub config: Config,
    pub load_warning: Option<String>,
    /// Startup only: how the config had to be recovered, for the app to
    /// show in VR (see `ConfigLoadNotice`). None on a clean load and
    /// after a reload.
    pub startup_notice: Option<ConfigLoadNotice>,
    /// No settings were read from any file: `config` is the defaults.
    pub all_default: bool,
    /// Saving would destroy something that could not be kept: config.toml
    /// exists but could not be read, is damaged and could not be moved or
    /// copied aside, or is from a newer version whose aside copy could
    /// not be written. Nothing is saved until a reload succeeds (which is
    /// why the warnings say "until", not "this run").
    hold_saves: bool,
    /// True when config.toml was missing, migrated, or recovered from a backup/corrupt file.
    needs_save: bool,
    /// Refuse to write through a linked folder (safefs.rs). Set when the
    /// app runs elevated; in normal mode a junction redirecting the
    /// config folder is the user's own setup and keeps working.
    reject_linked: bool,
}

/// Makes panel ids unique within one list, keeping every panel: the
/// first panel with an id keeps it, later duplicates (and empty ids,
/// which nothing can look up) get a numbered variant that collides with
/// no id in the list. Duplicate ids make `panel()` find only the first
/// and removal take all of them, so they are not left as they arrived.
fn dedupe_panel_ids(panels: &mut [PanelConfig]) {
    // The common case (all ids present and distinct) allocates nothing.
    let clean = panels.iter().enumerate().all(|(i, p)| {
        !p.id.is_empty() && panels[..i].iter().all(|q| q.id != p.id)
    });
    if clean {
        return;
    }
    let taken: std::collections::HashSet<String> =
        panels.iter().map(|p| p.id.clone()).filter(|id| !id.is_empty()).collect();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for p in panels.iter_mut() {
        let base = if p.id.is_empty() { "panel".to_string() } else { p.id.clone() };
        if !seen.contains(&base) && (base == p.id || !taken.contains(&base)) {
            seen.insert(base.clone());
            p.id = base;
            continue;
        }
        let mut n = 2;
        loop {
            let candidate = format!("{base}-{n}");
            if !seen.contains(&candidate) && !taken.contains(&candidate) {
                seen.insert(candidate.clone());
                p.id = candidate;
                break;
            }
            n += 1;
        }
    }
}

/// Brings a parsed config (primary or backup) to the current version:
/// a newer file is kept aside first, because saving drops the settings
/// this build doesn't know. When that copy cannot be written, saves are
/// held instead of silently dropping them.
fn adopt_loaded(
    mut cfg: Config,
    text: &str,
    source: &Path,
    load_warning: &mut Option<String>,
    hold_saves: &mut bool,
    reject_linked: bool,
) -> (Config, bool) {
    let newer = cfg.version > CONFIG_VERSION;
    if newer {
        let copy = source.with_file_name(format!(
            "{}.v{}",
            source.file_name().unwrap_or_default().to_string_lossy(),
            cfg.version
        ));
        let kept = crate::safefs::write_replace_guarded(&copy, text.as_bytes(), reject_linked).is_ok();
        if !kept {
            *hold_saves = true;
        }
        // Append, never replace: an earlier warning (unreadable or
        // damaged primary, saves held) must survive adopting a newer
        // backup or last-good copy.
        let note = format!(
            "Configuration version {} is newer than this build ({}). The file is left as it is until a setting is changed and saved; that save drops the settings this build does not know.{}",
            cfg.version,
            CONFIG_VERSION,
            if kept {
                format!(" A copy of the newer file is kept as {}.", copy.display())
            } else {
                " The newer file could not be kept aside, so changes are not saved until it can be (then reload).".into()
            }
        );
        *load_warning = Some(match load_warning.take() {
            Some(w) => format!("{w} {note}"),
            None => note,
        });
    }
    cfg.migrate();
    cfg.version = CONFIG_VERSION;
    cfg.sanitize();
    (cfg, newer)
}

impl ConfigStore {
    pub fn load(paths: AppPaths) -> Self {
        Self::load_guarded(paths, false)
    }

    /// As `load`; `reject_linked` (passed while elevated) also guards
    /// every later save and reload from this store (safefs.rs).
    pub fn load_guarded(paths: AppPaths, reject_linked: bool) -> Self {
        Self::load_inner(paths, false, reject_linked).0
    }

    /// `reload` is true when re-reading config.toml in a running app:
    /// there is no fallback to the backup and a corrupt primary is left
    /// where it is (not preserved aside), because the caller keeps the
    /// config already in use (D1). A file that would need salvaging is
    /// corrupt for reload's purposes: the running config is whole, the
    /// file is not. The second value says why the primary itself could
    /// not be used, when it could not.
    ///
    /// At startup the order is: config.toml whole, then config.toml item
    /// by item (only the unreadable items fall back to defaults), then
    /// the backup copy, then the copy from the last clean startup, and
    /// only then default settings. Every stage still starts; a damaged
    /// primary is kept aside first, and when it cannot be, saves are
    /// held so the next one cannot overwrite the only copy.
    fn load_inner(paths: AppPaths, reload: bool, reject_linked: bool) -> (Self, Option<String>) {
        let mut load_warning = None;
        let mut primary_error = Some("config.toml is missing".to_string());
        let primary = paths.config_file();
        let mut config = None;
        let mut hold_saves = false;
        let mut needs_save = !primary.exists();
        // How the primary failed, for the startup notice.
        let mut primary_damaged = false;
        let mut primary_unreadable = false;
        let mut salvaged: Option<Vec<String>> = None;
        let mut from_backup: Option<Vec<String>> = None;
        let mut from_last_good: Option<Vec<String>> = None;
        let mut fallback_unusable = false;
        let mut newer_version = false;
        let mut newer_unreadable = false;
        if primary.exists() {
            // Another program (antivirus, a sync tool) can hold the file for
            // a moment: try a few times.
            let mut read = std::fs::read_to_string(&primary);
            for _ in 0..5 {
                if read.is_ok() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
                read = std::fs::read_to_string(&primary);
            }
            match read {
                Ok(text) => match parse_config_text(&text) {
                    Ok(loaded) if reload && !loaded.dropped.is_empty() => {
                        primary_error = Some(format!(
                            "some settings in config.toml could not be read ({})",
                            dropped_summary(&loaded.dropped)
                        ));
                    }
                    Ok(loaded) => {
                        primary_error = None;
                        if loaded.version < CONFIG_VERSION || !loaded.dropped.is_empty() {
                            needs_save = true;
                        }
                        if !loaded.dropped.is_empty() {
                            // Part of the file did not read: keep the
                            // original aside before the repaired config
                            // is saved over it.
                            load_warning = Some(format!(
                                "Some settings could not be read and were reset to their defaults ({}).",
                                dropped_summary(&loaded.dropped)
                            ));
                            if !preserve_or_hold(&primary, reload, reject_linked, &mut hold_saves) {
                                load_warning = Some(format!(
                                    "{} The damaged file could not be kept aside, so changes are not saved until config.toml is fixed and reloaded.",
                                    load_warning.take().unwrap_or_default()
                                ));
                            }
                            salvaged = Some(loaded.dropped);
                        } else if !reload && loaded.version <= CONFIG_VERSION {
                            // Read cleanly: this text is the last known
                            // good config. Written once here, and only
                            // when it changed; ordinary saves do no
                            // extra work for it.
                            write_last_good(&paths, &text, reject_linked);
                        }
                        let (cfg, newer) = adopt_loaded(
                            loaded.cfg,
                            &text,
                            &primary,
                            &mut load_warning,
                            &mut hold_saves,
                            reject_linked,
                        );
                        newer_version = newer;
                        config = Some(cfg);
                    }
                    Err(err) if err.newer_unreadable => {
                        newer_unreadable = true;
                        // A newer file this build cannot read whole is
                        // not damaged: leave it exactly where it is and
                        // hold saves, so starting from the backup or
                        // defaults cannot overwrite it (D2).
                        hold_saves = true;
                        needs_save = false;
                        primary_error = Some(format!(
                            "config.toml is from a newer version and could not be read: {}",
                            err.message
                        ));
                        load_warning = Some(format!(
                            "The settings file is from a newer version and could not be read by this build ({}). It is left as it is and changes are not saved.",
                            err.message
                        ));
                    }
                    Err(err) => {
                        let err = err.message;
                        needs_save = true;
                        primary_damaged = true;
                        primary_error = Some(format!("could not parse config.toml: {err}"));
                        load_warning = Some(format!("Could not parse config: {err}"));
                        if !preserve_or_hold(&primary, reload, reject_linked, &mut hold_saves) {
                            // Starting is still right (the user may be in
                            // VR), but saving would overwrite the only
                            // copy of the damaged file.
                            load_warning = Some(format!(
                                "Could not parse config: {err}. The damaged file could not be kept aside, so changes are not saved until config.toml is fixed and reloaded."
                            ));
                        }
                    }
                },
                Err(err) => {
                    primary_unreadable = true;
                    primary_error = Some(format!("could not read config.toml: {err}"));
                    hold_saves = true;
                    needs_save = false;
                    load_warning = Some(format!(
                        "Could not read config: {err}. Changes are not saved until config.toml can be read again (fix the file, then reload), so the file is not replaced."
                    ));
                }
            }
        }
        // The backup, then the last-good copy: each read the same way as
        // the primary (item by item when it comes to that), each through
        // the same migration and newer-version handling.
        for (copy, is_backup) in [(paths.backup_file(), true), (paths.last_good_file(), false)] {
            if config.is_some() || reload || !copy.exists() {
                continue;
            }
            let read = std::fs::read_to_string(&copy)
                .map_err(|e| e.to_string())
                .and_then(|text| {
                    parse_config_text(&text)
                        .map(|loaded| (loaded, text))
                        .map_err(|e| e.message)
                });
            match read {
                Ok((loaded, text)) => {
                    let dropped = loaded.dropped;
                    let (cfg, _newer) = adopt_loaded(
                        loaded.cfg,
                        &text,
                        &copy,
                        &mut load_warning,
                        &mut hold_saves,
                        reject_linked,
                    );
                    config = Some(cfg);
                    needs_save = true;
                    let (what, slot) = if is_backup {
                        ("the backup copy", &mut from_backup)
                    } else {
                        ("the copy from the last clean startup", &mut from_last_good)
                    };
                    if !dropped.is_empty() {
                        // The copy itself is partly unreadable: keep
                        // its original bytes aside, or a later save
                        // rotation would overwrite them with the
                        // repaired config. If it cannot be kept, hold
                        // saves like a damaged primary.
                        preserve_or_hold(&copy, false, reject_linked, &mut hold_saves);
                    }
                    *slot = Some(dropped.clone());
                    // Keep any earlier warning (unreadable/corrupt
                    // primary): replacing it would hide that changes
                    // are not saved.
                    let mut note = format!("Settings loaded from {what}.");
                    if !dropped.is_empty() {
                        note.push_str(&format!(
                            " Some of its settings could not be read and were reset to their defaults ({}).",
                            dropped_summary(&dropped)
                        ));
                    }
                    load_warning = Some(match load_warning {
                        Some(w) => format!("{w} {note}"),
                        None => note,
                    });
                }
                Err(e) => {
                    fallback_unusable = true;
                    // A copy that exists but cannot be used must not
                    // pass silently as a plain first run on defaults.
                    let what = if is_backup {
                        "The backup copy"
                    } else {
                        "The copy from the last clean startup"
                    };
                    let note = format!("{what} could not be used either ({e}).");
                    load_warning = Some(match load_warning {
                        Some(w) => format!("{w} {note}"),
                        None => format!("{note} Starting with default settings."),
                    });
                }
            }
        }
        let startup_notice = if reload {
            None
        } else if let Some(dropped) = salvaged {
            Some(ConfigLoadNotice::Salvaged { dropped, saves_held: hold_saves })
        } else if newer_unreadable {
            // Not damaged, just newer: say that, not "damaged", even
            // though the backup or defaults are what is running.
            Some(ConfigLoadNotice::NewerVersion { saves_held: hold_saves })
        } else if let Some(dropped) = from_backup {
            Some(ConfigLoadNotice::FromBackup {
                dropped,
                saves_held: hold_saves,
                damaged: primary_damaged,
            })
        } else if let Some(dropped) = from_last_good {
            Some(ConfigLoadNotice::FromLastGood {
                dropped,
                saves_held: hold_saves,
                damaged: primary_damaged,
            })
        } else if newer_version {
            Some(ConfigLoadNotice::NewerVersion { saves_held: hold_saves })
        } else if primary_unreadable {
            Some(ConfigLoadNotice::Unreadable)
        } else if primary_damaged || fallback_unusable {
            Some(ConfigLoadNotice::Defaults { saves_held: hold_saves })
        } else {
            None
        };
        let all_default = config.is_none();
        let config = config.unwrap_or_default();
        (
            Self {
                paths,
                config,
                load_warning,
                startup_notice,
                all_default,
                hold_saves,
                needs_save,
                reject_linked,
            },
            primary_error,
        )
    }

    /// True when the loaded config should be written back to disk on startup
    /// (first run, migration from an older version, or recovery from a
    /// backup/corrupt file). A newer-version file is not written back:
    /// it stays untouched until the user changes a setting.
    pub fn needs_save(&self) -> bool {
        self.needs_save && !self.hold_saves
    }

    pub fn save(&mut self) -> std::io::Result<()> {
        if self.hold_saves {
            return Err(std::io::Error::other(
                "config.toml could not be read or kept aside; not replacing it",
            ));
        }
        // Only the config folder: an unrelated folder (plugins, logs)
        // failing to be created must not stop settings from saving.
        crate::safefs::create_dir_all_guarded(&self.paths.config_dir, self.reject_linked)?;
        self.config.sanitize();
        let mut saved = self.config.clone();
        saved.panels.retain(|p| !p.temporary);
        for profile in saved.profiles.values_mut() {
            profile.panels.retain(|p| !p.temporary);
        }
        let text = toml::to_string_pretty(&saved)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let path = self.paths.config_file();
        // The previous primary becomes the backup only once the new one is
        // safely written, and only when it reads cleanly as a config:
        // rotating first (or rotating corrupt, empty, version-less or
        // partly unreadable bytes) would destroy the last good backup
        // exactly when it is needed.
        let old = std::fs::read(&path).ok().filter(|bytes| {
            std::str::from_utf8(bytes)
                .is_ok_and(|t| parse_config_text(t).is_ok_and(|loaded| loaded.dropped.is_empty()))
        });
        crate::safefs::write_replace_guarded(&path, text.as_bytes(), self.reject_linked)?;
        if let Some(old) = old {
            let _ = crate::safefs::write_replace_guarded(&self.paths.backup_file(), &old, self.reject_linked);
        }
        self.needs_save = false;
        Ok(())
    }

    /// Re-reads config.toml, for picking up edits made outside the app.
    /// Returns true when the config in use was replaced by the file's.
    /// When the file is missing, unreadable or corrupt, the config in
    /// use is kept as it is -- a failed reload must not throw away the
    /// settings that are working, nor write anything over the file --
    /// and `load_warning` says why. Recovering from the backup is a
    /// startup-only path (`load`).
    pub fn reload(&mut self) -> bool {
        let (fresh, primary_error) = Self::load_inner(self.paths.clone(), true, self.reject_linked);
        if let Some(reason) = primary_error {
            self.load_warning = Some(format!(
                "Could not reload config ({reason}). The current settings were kept and config.toml was left unchanged."
            ));
            return false;
        }
        self.config = fresh.config;
        self.startup_notice = None;
        self.hold_saves = fresh.hold_saves;
        self.needs_save = fresh.needs_save;
        self.load_warning = fresh.load_warning;
        true
    }
}

/// A profile name usable as a file name.
fn file_safe(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { '_' } else { c })
        .collect();
    let s = s.trim().trim_end_matches(['.', ' ']).to_string();
    if s.is_empty() {
        return "profile".into();
    }
    // Windows device names stay reserved with any extension ("CON.toml",
    // "CON.txt.toml"), so judge by the part before the first dot.
    let stem = s.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0');
    if reserved {
        format!("_{s}")
    } else {
        s
    }
}

/// `stem` cut to fit a file name: Windows allows 255 characters per name
/// component, and the export numbering (` (2)`) plus `.toml` still have
/// to fit after it. Cut on a character boundary, and not leaving the
/// trailing dots/spaces Windows would strip anyway.
fn truncate_file_stem(stem: &str) -> String {
    const MAX_STEM_BYTES: usize = 180;
    if stem.len() <= MAX_STEM_BYTES {
        return stem.to_string();
    }
    let mut cut = MAX_STEM_BYTES;
    while !stem.is_char_boundary(cut) {
        cut -= 1;
    }
    let cut = stem[..cut].trim_end_matches(['.', ' ']);
    if cut.is_empty() { "profile".into() } else { cut.to_string() }
}

/// Profile files in a folder (newest first), for importing.
pub fn profile_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|e| e.eq_ignore_ascii_case("toml")).unwrap_or(false))
        // A folder named `x.toml` is not an importable profile.
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file()))
        .map(|p| (std::fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), p))
        .collect();
    // Newest first; the path breaks mtime ties so the order is stable.
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    files.into_iter().map(|(_, p)| p).collect()
}

/// Keeps the damaged primary aside at startup; when it cannot be kept,
/// holds saves so the next one cannot overwrite the only copy. Returns
/// false only in that held case. On reload nothing is preserved (D1:
/// the file is left where it is) and nothing is held by this.
fn preserve_or_hold(
    primary: &Path,
    reload: bool,
    reject_linked: bool,
    hold_saves: &mut bool,
) -> bool {
    if reload || preserve_corrupt(primary, reject_linked) {
        return true;
    }
    *hold_saves = true;
    false
}

/// Keeps `text` (config.toml as read cleanly at this startup) as the
/// last-good copy, unless it already holds exactly that. A failure is
/// only logged: the copy is a fallback, never a reason not to start.
fn write_last_good(paths: &AppPaths, text: &str, reject_linked: bool) {
    let copy = paths.last_good_file();
    if std::fs::read(&copy).is_ok_and(|bytes| bytes == text.as_bytes()) {
        return;
    }
    if let Err(e) = crate::safefs::write_replace_guarded(&copy, text.as_bytes(), reject_linked) {
        log::warn!("could not keep the last-good config copy {}: {e}", copy.display());
    }
}

/// Keeps a damaged config.toml aside as `config.toml.unreadable-<stamp>`:
/// moved there when it can be, copied when the move fails (a locked file,
/// a folder that will not take the rename). Returns false when neither
/// worked, so the caller can hold saves instead of letting the next one
/// overwrite the only copy of the damaged file.
fn preserve_corrupt(path: &Path, reject_linked: bool) -> bool {
    // Elevated (D5): a config folder reached through a junction is not
    // written through, not even to keep a damaged file aside. The caller
    // holds saves instead, as with any other preserve failure.
    if reject_linked && crate::safefs::has_link(path) {
        log::warn!(
            "not preserving the unreadable config {} through a link or junction while elevated",
            path.display()
        );
        return false;
    }
    let stamp = crate::time::LocalTime::now().format("%Y%m%d-%H%M%S");
    preserve_corrupt_stamped(path, &stamp, &|from, to| std::fs::rename(from, to))
}

fn preserve_corrupt_stamped(
    path: &Path,
    stamp: &str,
    rename: &dyn Fn(&Path, &Path) -> std::io::Result<()>,
) -> bool {
    // Second precision: a second corruption within the same second must
    // not overwrite the first preserved copy.
    for n in 1.. {
        let suffix = if n == 1 {
            format!(".unreadable-{stamp}")
        } else {
            format!(".unreadable-{stamp}-{n}")
        };
        // Append to the full name: config.toml keeps its usual
        // config.toml.unreadable-<stamp>, and a preserved backup or
        // last-good copy does not collide with it.
        let dest = path.with_file_name(format!(
            "{}{suffix}",
            path.file_name().unwrap_or_default().to_string_lossy()
        ));
        if dest.exists() {
            continue;
        }
        match rename(path, &dest) {
            Ok(()) => return true,
            Err(rename_err) => {
                // Copy instead, created new so a copy that appeared in
                // the meantime is never overwritten. The damaged file
                // itself stays; the next save may replace it now that a
                // copy is kept.
                use std::io::Write;
                let copied = std::fs::read(path).and_then(|bytes| {
                    let mut f = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&dest)?;
                    // A copy that fails partway must not leave a torn
                    // file behind that looks preserved.
                    if let Err(e) = f.write_all(&bytes).and_then(|()| f.sync_all()) {
                        drop(f);
                        let _ = std::fs::remove_file(&dest);
                        return Err(e);
                    }
                    Ok(())
                });
                match copied {
                    Ok(()) => return true,
                    // Someone else took this name between the check and
                    // the copy: the next numbered name is free to try.
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(copy_err) => {
                        log::warn!(
                            "could not preserve the unreadable config as {}: rename: {rename_err}; copy: {copy_err}",
                            dest.display()
                        );
                        return false;
                    }
                }
            }
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_users_own_folders_go_with_an_uninstall() {
        let root = std::env::temp_dir().join(format!("asprena-users-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut p = AppPaths::for_test(&root);
        (p.config_dir, p.data_dir) = (root.join("roaming").join(APP_NAME), root.join("local").join(APP_NAME));
        std::fs::create_dir_all(&p.config_dir).unwrap();
        assert!(p.users_folders().is_empty(), "portable");
        p.portable = false;
        assert_eq!(p.users_folders(), [p.config_dir.clone()], "the other is not there");
        std::fs::create_dir_all(&p.data_dir).unwrap();
        assert_eq!(p.users_folders(), [p.config_dir.clone(), p.data_dir.clone()]);
        p.config_dir = root.join("roaming");
        assert_eq!(p.users_folders(), [p.data_dir.clone()], "not named after the app");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn monitor_source_without_device_still_reads() {
        #[derive(Deserialize, Serialize)]
        struct W {
            source: CaptureSource,
        }
        let w: W = toml::from_str("source = { type = \"monitor\", index = 1 }").unwrap();
        assert_eq!(w.source, CaptureSource::monitor(1));
        // No device: written as before.
        assert!(!toml::to_string(&w).unwrap().contains("device"));
        let tied = W { source: CaptureSource::Monitor { index: 0, device: "\\\\?\\DISPLAY#X".into() } };
        let back: W = toml::from_str(&toml::to_string(&tied).unwrap()).unwrap();
        assert_eq!(back.source, tied.source);
    }

    #[test]
    fn monitor_matches_by_device_even_after_index_changes() {
        let panel_a = CaptureSource::Monitor { index: 0, device: "\\\\?\\DISPLAY#A".into() };
        let panel_b = CaptureSource::Monitor { index: 1, device: "\\\\?\\DISPLAY#B".into() };
        // Display A moved to index 1 after hot-plug; panel A still matches, panel B does not.
        assert!(panel_a.matches_monitor(1, "\\\\?\\DISPLAY#A"));
        assert!(!panel_b.matches_monitor(1, "\\\\?\\DISPLAY#A"));
        // Legacy setting without device falls back to index.
        let legacy = CaptureSource::monitor(1);
        assert!(legacy.matches_monitor(1, "\\\\?\\DISPLAY#A"));
        assert!(!legacy.matches_monitor(0, "\\\\?\\DISPLAY#A"));
        // Empty target_device also falls back to index.
        assert!(panel_a.matches_monitor(0, ""));
        assert!(!panel_a.matches_monitor(1, ""));
        // Non-monitor sources never match.
        let win = CaptureSource::Window { hwnd: 1, title: "t".into(), process: "p".into() };
        assert!(!win.matches_monitor(0, "\\\\?\\DISPLAY#A"));
        assert!(!CaptureSource::TestPattern.matches_monitor(0, "\\\\?\\DISPLAY#A"));
    }

    #[test]
    fn each_sound_effect_has_its_own_volume() {
        let mut cfg = Config::default();
        cfg.notifications.volume = 0.3;
        cfg.keyboard.sound_volume = 0.8;
        assert!((cfg.effect_volume("notification") - 0.3).abs() < 1e-6);
        assert!((cfg.effect_volume("keyboard_type") - 0.8).abs() < 1e-6);
        assert!((cfg.effect_volume("key_press") - 0.8).abs() < 1e-6);
        assert!((cfg.effect_volume("sounds/ding") - 0.3).abs() < 1e-6);
        cfg.keyboard.keypress_sound = false;
        assert_eq!(cfg.effect_volume("keyboard_type"), 0.0);
        assert!((cfg.effect_volume("notification") - 0.3).abs() < 1e-6);
        cfg.notifications.sound = false;
        assert_eq!(cfg.effect_volume("notification"), 0.0);
    }

    #[test]
    fn temporary_panels_are_not_kept() {
        let mut cfg = Config::default();
        let mut p = PanelConfig::default();
        p.id = "ldp-1".into();
        p.temporary = true;
        cfg.panels.push(p);
        let snap = ProfileSnapshot::capture(&cfg);
        assert!(snap.panels.iter().all(|p| !p.temporary));
        snap.apply(&mut cfg);
        assert!(cfg.panels.iter().any(|p| p.id == "ldp-1"), "kept for this run");
        // config.toml: ConfigStore::save writes a copy without them.
    }

    #[test]
    fn default_round_trip() {
        let cfg = Config::default();
        let text = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.panels.len(), 1);
        assert_eq!(back.version, CONFIG_VERSION);
        assert!(back.profiles.contains_key("Default"));
    }

    #[test]
    fn old_deadzone_value_still_loads() {
        // Configs saved before the deadzone became fixed still carry it.
        let text = "[input]\ndeadzone = 0.3\nscroll_speed = 2.0\n";
        let cfg: Config = toml::from_str(text).unwrap();
        assert_eq!(cfg.input.scroll_speed, 2.0);
    }

    #[test]
    fn profiles_switch() {
        let mut cfg = Config::default();
        cfg.panels[0].width_m = 2.0;
        assert!(cfg.save_profile_as("Wide"));
        // Switching away snapshots the current state into Wide.
        assert!(cfg.switch_profile("Default"));
        cfg.panels[0].width_m = 1.2;
        assert!(cfg.switch_profile("Wide"));
        assert!((cfg.panels[0].width_m - 2.0).abs() < 1e-6);
        assert!(cfg.switch_profile("Default"));
        assert!((cfg.panels[0].width_m - 1.2).abs() < 1e-6);
        assert!(cfg.delete_profile("Wide"));
    }

    #[test]
    fn store_round_trip() {
        let unique = format!(
            "asprena-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(unique);
        let paths = AppPaths::for_test(&root);
        let mut store = ConfigStore::load(paths.clone());
        store.config.keyboard.sound_volume = 0.42;
        store.save().unwrap();
        let store2 = ConfigStore::load(paths);
        assert!((store2.config.keyboard.sound_volume - 0.42).abs() < 1e-6);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn sanitize_makes_panel_ids_unique_without_dropping_panels() {
        let panel = |id: &str| PanelConfig { id: id.into(), ..PanelConfig::default() };
        let mut cfg = Config::default();
        cfg.panels = vec![panel("a"), panel("a"), panel("a-2"), panel(""), panel("panel"), panel("")];
        cfg.profiles.insert(
            "P".into(),
            ProfileSnapshot { panels: vec![panel("x"), panel("x")], ..ProfileSnapshot::default() },
        );
        cfg.sanitize();
        let ids: Vec<&str> = cfg.panels.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids.len(), 6, "no panel is dropped");
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len(), "ids are unique: {ids:?}");
        assert_eq!(ids[0], "a", "the first panel keeps its id");
        assert_eq!(ids[2], "a-2", "an existing id is not taken by a duplicate");
        assert_eq!(ids[4], "panel", "an existing id is not taken by an empty one");
        let profile_ids: Vec<&str> =
            cfg.profiles["P"].panels.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(profile_ids, ["x", "x-2"], "profile snapshots are deduped too");
        // Sanitising again changes nothing.
        let before = ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        cfg.sanitize();
        assert_eq!(cfg.panels.iter().map(|p| p.id.clone()).collect::<Vec<_>>(), before);
    }

    #[test]
    fn sanitize_clamps() {
        let mut cfg = Config::default();
        cfg.keyboard.width_m = 99.0;
        cfg.performance.target_fps = 0;
        cfg.sanitize();
        assert!(cfg.keyboard.width_m <= 3.0);
        assert!(cfg.performance.target_fps >= 30);
    }

    #[test]
    fn migrate_from_v3_fixes_old_defaults_only() {
        let mut cfg = Config::default();
        cfg.version = 3;
        cfg.panels[0].pinned = true;
        cfg.keyboard.curvature = 0.22;
        cfg.wrist_menu.offset_m = [0.0, 0.055, 0.045];
        cfg.wrist_menu.rotation_deg = [62.0, 0.0, 0.0];
        let mut custom = cfg.clone();
        custom.keyboard.curvature = 0.25;
        custom.wrist_menu.offset_m = [0.01, 0.02, 0.03];
        cfg.migrate();
        custom.migrate();
        assert!(!cfg.panels[0].pinned);
        assert_eq!(cfg.keyboard.curvature, 0.0);
        assert_eq!(cfg.wrist_menu.rotation_deg, WristMenuConfig::default().rotation_deg);
        assert!(cfg.wrist_menu.auto_place && !custom.wrist_menu.auto_place);
        let mut v4 = Config::default();
        v4.version = 4;
        v4.wrist_menu.rotation_deg = [-20.0, -90.0, 0.0];
        v4.wrist_menu.width_m = 0.34;
        v4.capture.target_fps = 60;
        v4.migrate();
        assert_eq!(v4.wrist_menu.rotation_deg[2], 180.0);
        assert_eq!(v4.wrist_menu.width_m, WristMenuConfig::default().width_m);
        assert_eq!(v4.capture.target_fps, 24);
        assert_eq!(custom.keyboard.curvature, 0.25);
        assert_eq!(custom.wrist_menu.offset_m, [0.01, 0.02, 0.03]);
    }

    /// Configs with the keyboard settings from before v1 (layouts, draft line) still load.
    #[test]
    fn old_keyboard_settings_load() {
        let text = r#"
[keyboard]
default_mode = "jp_flick"
show_draft = false
show_suggestions = true
width_m = 1.2
"#;
        let cfg: Config = toml::from_str(text).unwrap();
        assert_eq!(cfg.keyboard.width_m, 1.2);
        let saved = toml::to_string(&cfg).unwrap();
        assert!(!saved.contains("default_mode") && !saved.contains("show_draft"), "{saved}");
    }

    /// Configs that put the wrist menu on the head, which was taken out, still load: it goes
    /// on the left hand.
    #[test]
    fn head_anchored_wrist_menu_loads_on_the_left_hand() {
        let text = r#"
[wrist_menu]
anchor = "hmd"
width_m = 0.2
"#;
        let cfg: Config = toml::from_str(text).unwrap();
        assert_eq!(cfg.wrist_menu.anchor, WristMenuAnchor::LeftHand);
        assert_eq!(cfg.wrist_menu.width_m, 0.2);
        let saved = toml::to_string(&cfg).unwrap();
        assert!(saved.contains("anchor = \"left_hand\"") && !saved.contains("hmd"), "{saved}");
    }

    /// Configs with the parallax wallpaper settings from before v1 still load.
    #[test]
    fn old_parallax_settings_load() {
        let text = r#"
[appearance]
wallpaper = "C:\\a.png"
wallpaper_dim = 0.4
wallpaper_parallax = true
wallpaper_parallax_strength = 0.5
"#;
        let cfg: Config = toml::from_str(text).unwrap();
        assert_eq!(cfg.appearance.wallpaper, "C:\\a.png");
        assert_eq!(cfg.appearance.wallpaper_dim, 0.4);
        let saved = toml::to_string(&cfg).unwrap();
        assert!(!saved.contains("parallax"), "{saved}");
    }

    /// Configs saved before the "watch" → "wrist menu" rename still load.
    #[test]
    fn old_watch_names_load() {
        let text = r#"
[notifications]
toast_position = "watch"

[watch]
width_m = 0.2

[profiles.Default.watch]
width_m = 0.3
"#;
        let cfg: Config = toml::from_str(text).unwrap();
        assert_eq!(cfg.notifications.toast_position, ToastPosition::WristMenu);
        assert_eq!(cfg.wrist_menu.width_m, 0.2);
        assert_eq!(cfg.profiles["Default"].wrist_menu.width_m, 0.3);
        // Saved again under the new names.
        let saved = toml::to_string(&cfg).unwrap();
        assert!(saved.contains("[wrist_menu]") && !saved.contains("[watch]"));
    }

    /// A profile written by export comes back by import under a new name.
    #[test]
    fn profile_export_import_round_trip() {
        let dir = std::env::temp_dir().join("asprena-profile-test");
        let _ = std::fs::remove_dir_all(&dir);
        let mut cfg = Config::default();
        cfg.active_profile = "My: profile".into();
        cfg.keyboard.width_m = 0.77;
        let path = cfg.export_profile(&dir, false).unwrap();
        assert_eq!(path.file_name().unwrap(), "My_ profile.toml");
        assert_eq!(profile_files(&dir), vec![path.clone()]);
        let name = cfg.import_profile(&path).unwrap();
        assert_eq!(name, "My_ profile");
        assert_eq!(cfg.profiles[&name].keyboard.width_m, 0.77);
        assert_eq!(cfg.import_profile(&path).unwrap(), "My_ profile (2)");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_overwrites_its_own_file_and_refuses_a_name_clash() {
        let dir = store_dir("export-collision");
        let out = dir.join("profiles");
        // "a:b" and "a?b" both become the file name "a_b": with both in
        // the config, exporting either is refused instead of overwriting
        // the other's file or piling up numbered copies.
        let mut cfg = Config::default();
        cfg.profiles.insert("a:b".into(), ProfileSnapshot::default());
        cfg.profiles.insert("a?b".into(), ProfileSnapshot::default());
        cfg.active_profile = "a:b".into();
        let err = cfg.export_profile(&out, false).unwrap_err();
        assert!(err.contains("a?b") && err.contains("a_b.toml"), "{err}");
        assert!(!out.join("a_b.toml").exists(), "nothing written on a clash");
        // Case alone is not a difference on Windows.
        cfg.profiles.remove("a?b");
        cfg.profiles.insert("A_B".into(), ProfileSnapshot::default());
        assert!(cfg.export_profile(&out, false).is_err());
        cfg.profiles.remove("A_B");

        // Without the clash, re-exporting overwrites the same file even
        // after the settings changed; no numbered copies appear.
        cfg.keyboard.width_m = 0.77;
        let path = cfg.export_profile(&out, false).unwrap();
        assert_eq!(path.file_name().unwrap(), "a_b.toml");
        cfg.keyboard.width_m = 0.99;
        assert_eq!(cfg.export_profile(&out, false).unwrap(), path);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("0.99"), "changed export replaced the file: {text}");
        assert!(!out.join("a_b (2).toml").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_truncates_a_long_profile_name_and_refuses_a_truncated_clash() {
        let dir = store_dir("export-long");
        let out = dir.join("profiles");
        let mut cfg = Config::default();
        cfg.active_profile = "x".repeat(300);
        let path = cfg.export_profile(&out, false).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.len() <= 255, "{name}");
        assert!(path.exists());
        // Another long name that only differs past the cut lands on the
        // same truncated stem: refused, not numbered or overwritten.
        cfg.profiles
            .insert(format!("{}y", "x".repeat(300)), ProfileSnapshot::default());
        let before = std::fs::read(&path).unwrap();
        assert!(cfg.export_profile(&out, false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before, "first export untouched");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_trims_the_name_and_refuses_an_oversized_file() {
        let dir = store_dir("import-trim-size");
        let file = dir.join("  Foo  .toml");
        std::fs::write(&file, toml::to_string(&ProfileSnapshot::default()).unwrap()).unwrap();
        let mut cfg = Config::default();
        assert_eq!(cfg.import_profile(&file).unwrap(), "Foo");

        let big = dir.join("Big.toml");
        std::fs::write(&big, vec![b'#'; 1024 * 1024 + 1]).unwrap();
        let err = cfg.import_profile(&big).unwrap_err();
        assert!(err.contains("larger than 1 MiB"), "{err}");
        assert!(!cfg.profiles.contains_key("Big"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn needs_save_tracks_first_run_and_migration() {
        let dir = std::env::temp_dir().join(format!(
            "asprena-cfg-needs-save-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let paths = AppPaths::for_test(&dir);
        let mut first = ConfigStore::load(paths.clone());
        assert!(first.needs_save(), "missing config.toml should need initial save");
        assert!(first.all_default);
        first.save().unwrap();
        assert!(!first.needs_save());

        let clean = ConfigStore::load(paths.clone());
        assert!(!clean.all_default, "saved settings keep their language");
        assert!(!clean.needs_save(), "clean current-version config should not need startup save");

        std::fs::write(paths.config_file(), "version = 0\n").unwrap();
        let migrated = ConfigStore::load(paths.clone());
        assert!(migrated.needs_save(), "migrated config should need startup save");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reduced_motion_becomes_no_animation() {
        let mut cfg: Config = toml::from_str("[appearance]\nreduce_motion = true\n[capture]\nmax_panels = 3\n").unwrap();
        cfg.sanitize();
        assert_eq!(cfg.appearance.open_animation, PanelAnimation::None);
        assert!(!toml::to_string(&cfg).unwrap().contains("reduce_motion"));
        // Someone who had it off keeps the animation.
        let mut cfg = Config::default();
        cfg.sanitize();
        assert_eq!(cfg.appearance.open_animation, PanelAnimation::FromWrist);
    }

    #[test]
    fn sanitize_reaches_every_section() {
        let mut cfg = Config::default();
        cfg.new_panel.brightness = f32::NAN;
        cfg.new_panel.sharpness = 99.0;
        cfg.wrist_menu.opacity = f32::INFINITY;
        cfg.wrist_menu.offset_m = [f32::NAN, 0.0, f32::INFINITY];
        cfg.wrist_menu.rotation_deg = [0.0, f32::NAN, 0.0];
        cfg.notifications.history_seconds = -5.0;
        cfg.settings_width_m = f32::NAN;
        cfg.deck_anchor = Some([0.0, 0.0, 0.0, 0.0, 0.0, f32::NAN, 1.0]);
        cfg.keyboard_pose = Some([f32::INFINITY; 7]);
        cfg.last_hmd_transform = Some([f32::NAN; 12]);
        cfg.sanitize();
        assert_eq!(cfg.new_panel.brightness, 1.0);
        assert_eq!(cfg.new_panel.sharpness, 1.0);
        assert!((0.0..=1.0).contains(&cfg.wrist_menu.opacity));
        assert!(cfg.wrist_menu.offset_m.iter().all(|v| v.is_finite()));
        assert!(cfg.wrist_menu.rotation_deg.iter().all(|v| v.is_finite()));
        assert_eq!(cfg.notifications.history_seconds, 0.0);
        assert_eq!(cfg.settings_width_m, Config::default().settings_width_m);
        assert!(cfg.deck_anchor.is_none() && cfg.keyboard_pose.is_none());
        assert!(cfg.last_hmd_transform.is_none());
    }

    #[test]
    fn sanitize_stores_the_missing_active_profile_sanitised() {
        let mut cfg = Config::default();
        cfg.active_profile = "Ghost".into();
        cfg.appearance.ui_scale = f32::NAN;
        cfg.keyboard.width_m = 99.0;
        cfg.sanitize();
        let ghost = &cfg.profiles["Ghost"];
        assert!(ghost.appearance.ui_scale.is_finite());
        assert!(ghost.keyboard.width_m <= 3.0);
    }

    #[test]
    fn deleting_the_active_profile_sanitises_default() {
        let mut cfg = Config::default();
        // A stored Default can hold raw values; only the top level is
        // sanitised when the file loads.
        let raw = cfg.profiles.get_mut("Default").unwrap();
        raw.keyboard.width_m = 99.0;
        raw.panels.clear();
        assert!(cfg.save_profile_as("Mine"));
        assert!(cfg.delete_profile("Mine"));
        assert_eq!(cfg.active_profile, "Default");
        assert!(cfg.keyboard.width_m <= 3.0);
        assert!(!cfg.panels.is_empty());
    }

    #[test]
    fn import_sanitises_the_snapshot() {
        let dir = std::env::temp_dir().join(format!("asprena-import-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Raw.toml");
        std::fs::write(
            &path,
            "[keyboard]\nwidth_m = nan\n[[panels]]\nwidth_m = 999.0\nvisible = false\n",
        )
        .unwrap();
        let mut cfg = Config::default();
        let name = cfg.import_profile(&path).unwrap();
        let snap = &cfg.profiles[&name];
        assert!(snap.keyboard.width_m.is_finite() && snap.keyboard.width_m <= 3.0);
        assert!(snap.panels[0].width_m <= 6.0);
        assert!(snap.panels.iter().any(|p| p.visible));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn snapshot_sanitize_drops_temporary_panels_first() {
        let panel = |id: &str, visible: bool, temporary: bool| PanelConfig {
            id: id.into(),
            visible,
            temporary,
            ..PanelConfig::default()
        };
        let mut snap = ProfileSnapshot {
            panels: vec![panel("temp", true, true), panel("a", false, false), panel("b", false, false)],
            ..ProfileSnapshot::default()
        };
        snap.sanitize();
        assert_eq!(snap.panels.len(), 2);
        assert!(snap.panels.iter().any(|p| p.visible), "not all invisible");
    }

    #[test]
    fn file_safe_avoids_windows_device_names() {
        assert_eq!(file_safe("CON"), "_CON");
        assert_eq!(file_safe("con.txt"), "_con.txt");
        assert_eq!(file_safe("COM1"), "_COM1");
        assert_eq!(file_safe("lpt9"), "_lpt9");
        assert_eq!(file_safe("Console"), "Console");
        assert_eq!(file_safe("COM0"), "COM0");
        assert_eq!(file_safe("foo. ."), "foo");
        assert_eq!(file_safe(""), "profile");
    }

    #[test]
    fn labels_and_volumes_survive_extreme_values() {
        assert_eq!(
            CaptureSource::monitor(u32::MAX).short_label(),
            format!("Display {}", u32::MAX)
        );
        let mut cfg = Config::default();
        cfg.notifications.volume = f32::NAN;
        cfg.keyboard.sound_volume = f32::NAN;
        assert_eq!(cfg.effect_volume("notification"), 0.0);
        assert_eq!(cfg.effect_volume("key_press"), 0.0);
        cfg.notifications.volume = f32::INFINITY;
        assert_eq!(cfg.effect_volume("notification"), 1.0);
    }

    #[test]
    fn new_profile_name_never_collides() {
        let mut cfg = Config::default();
        cfg.profiles.insert("Profile".into(), ProfileSnapshot::default());
        for i in 1..1000 {
            cfg.profiles.insert(format!("Profile {i}"), ProfileSnapshot::default());
        }
        assert_eq!(cfg.new_profile_name(), "Profile 1000");
    }

    fn store_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "asprena-cfg-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("config")).unwrap();
        dir
    }

    #[test]
    fn backup_is_migrated_and_the_first_warning_is_kept() {
        let dir = store_dir("backup-migrate");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.config_file(), "broken = [\n").unwrap();
        // v3 panels started pinned; migration unpins them.
        std::fs::write(paths.backup_file(), "version = 3\n[[panels]]\npinned = true\n").unwrap();
        let store = ConfigStore::load(paths.clone());
        assert_eq!(store.config.version, CONFIG_VERSION);
        assert!(!store.config.panels[0].pinned, "backup went through migration");
        let warning = store.load_warning.as_deref().unwrap_or("");
        assert!(warning.contains("Could not parse"), "{warning}");
        assert!(warning.contains("backup copy"), "{warning}");
        assert!(store.needs_save());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn future_version_that_cannot_be_kept_aside_holds_saves() {
        let dir = store_dir("future-hold");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.config_file(), "version = 99\n").unwrap();
        // The aside copy cannot be written over a folder.
        std::fs::create_dir_all(paths.config_dir.join("config.toml.v99")).unwrap();
        let mut store = ConfigStore::load(paths.clone());
        let warning = store.load_warning.as_deref().unwrap_or("");
        assert!(warning.contains("could not be kept aside"), "{warning}");
        assert_eq!(
            store.startup_notice,
            Some(ConfigLoadNotice::NewerVersion { saves_held: true })
        );
        assert!(!store.needs_save());
        assert!(store.save().is_err(), "saving would drop unknown settings");
        // The newer file is untouched.
        assert_eq!(std::fs::read_to_string(paths.config_file()).unwrap(), "version = 99\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn future_version_is_left_alone_until_a_setting_is_saved() {
        let dir = store_dir("future-keep");
        let paths = AppPaths::for_test(&dir);
        let newer = "version = 99\n[general]\nlanguage = \"ja\"\n[some_future_section]\nknob = 3\n";
        std::fs::write(paths.config_file(), newer).unwrap();
        let mut store = ConfigStore::load(paths.clone());
        assert_eq!(store.config.general.language, Language::Ja, "known settings still apply");
        assert!(!store.needs_save(), "starting this build must not downgrade the file");
        assert_eq!(std::fs::read_to_string(paths.config_file()).unwrap(), newer);
        assert_eq!(
            std::fs::read_to_string(paths.config_dir.join("config.toml.v99")).unwrap(),
            newer,
            "the newer file is kept aside"
        );
        let warning = store.load_warning.as_deref().unwrap_or("");
        assert!(warning.contains("left as it is until"), "{warning}");
        // Reloading it does not write it back either.
        assert!(store.reload());
        assert!(!store.needs_save());
        assert_eq!(std::fs::read_to_string(paths.config_file()).unwrap(), newer);
        // The first real save (the user changed a setting) rewrites it at
        // this build's version, as the warning said.
        store.save().unwrap();
        let saved = std::fs::read_to_string(paths.config_file()).unwrap();
        assert!(saved.contains(&format!("version = {CONFIG_VERSION}")), "{saved}");
        assert!(!saved.contains("some_future_section"), "{saved}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unusable_backup_is_warned_about_not_silently_defaulted() {
        // Primary missing, backup corrupt: defaults, but said out loud.
        let dir = store_dir("backup-corrupt");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.backup_file(), "broken = [\n").unwrap();
        let store = ConfigStore::load(paths.clone());
        let warning = store.load_warning.as_deref().unwrap_or("");
        assert!(warning.contains("backup copy could not be used"), "{warning}");
        assert!(warning.contains("default settings"), "{warning}");
        // The corrupt backup is left where it is for the user to inspect.
        assert_eq!(std::fs::read_to_string(paths.backup_file()).unwrap(), "broken = [\n");
        let _ = std::fs::remove_dir_all(&dir);

        // Both corrupt: the warning names both, not just the primary.
        let dir = store_dir("both-corrupt");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.config_file(), "broken = [\n").unwrap();
        std::fs::write(paths.backup_file(), "also broken = [\n").unwrap();
        let store = ConfigStore::load(paths.clone());
        let warning = store.load_warning.as_deref().unwrap_or("");
        assert!(warning.contains("Could not parse config"), "{warning}");
        assert!(warning.contains("backup copy could not be used"), "{warning}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_rotates_only_a_parseable_previous_primary() {
        let dir = store_dir("rotate");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.config_file(), "version = 7\n[general]\nlanguage = \"ja\"\n").unwrap();
        let mut store = ConfigStore::load(paths.clone());
        store.save().unwrap();
        let backup = std::fs::read_to_string(paths.backup_file()).unwrap();
        assert!(backup.contains("\"ja\""), "previous primary became the backup: {backup}");
        // Corrupted from outside: saving must not rotate the corrupt bytes
        // over the last good backup.
        std::fs::write(paths.config_file(), "broken = [\n").unwrap();
        store.save().unwrap();
        assert_eq!(std::fs::read_to_string(paths.backup_file()).unwrap(), backup);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reload_keeps_the_current_config_when_the_file_is_broken() {
        let dir = store_dir("reload");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.config_file(), "version = 7\n[general]\nlanguage = \"ja\"\n").unwrap();
        let mut store = ConfigStore::load(paths.clone());
        assert_eq!(store.config.general.language, Language::Ja);
        // Broken primary, good backup: reload must not fall back to the
        // backup (or defaults), must not write over the broken file, and
        // must not move it aside either.
        std::fs::write(paths.backup_file(), "version = 7\n").unwrap();
        std::fs::write(paths.config_file(), "broken = [\n").unwrap();
        assert!(!store.reload(), "a broken file does not replace the config");
        assert_eq!(store.config.general.language, Language::Ja, "current config kept");
        assert_eq!(std::fs::read_to_string(paths.config_file()).unwrap(), "broken = [\n");
        let warning = store.load_warning.as_deref().unwrap_or("");
        assert!(warning.contains("current settings were kept"), "{warning}");
        assert!(!store.needs_save(), "nothing is written back after a failed reload");
        // A missing file is kept the same way.
        std::fs::remove_file(paths.config_file()).unwrap();
        assert!(!store.reload());
        assert_eq!(store.config.general.language, Language::Ja);
        assert!(!paths.config_file().exists(), "reload does not recreate the file");
        // Fixed file: reload takes it over again.
        std::fs::write(paths.config_file(), "version = 7\n").unwrap();
        assert!(store.reload());
        assert!(store.load_warning.is_none());
        assert_ne!(store.config.general.language, Language::Ja);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn profile_files_skips_folders_and_orders_ties_by_path() {
        let dir = store_dir("profile-files");
        let profiles = dir.join("profiles");
        std::fs::create_dir_all(profiles.join("folder.toml")).unwrap();
        let stamp = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        for name in ["b.toml", "a.toml", "c.txt"] {
            let path = profiles.join(name);
            std::fs::write(&path, "").unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(stamp)
                .unwrap();
        }
        let names: Vec<String> = profile_files(&profiles)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a.toml", "b.toml"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_drops_temporary_panels_inside_profiles_too() {
        let dir = store_dir("temp-profile");
        let paths = AppPaths::for_test(&dir);
        let mut store = ConfigStore::load(paths.clone());
        let mut snapshot = ProfileSnapshot::default();
        let mut panel = PanelConfig::default();
        panel.title = "TempPanelXYZ".into();
        panel.temporary = true;
        snapshot.panels.push(panel);
        store.config.profiles.insert("X".into(), snapshot);
        store.save().unwrap();
        let text = std::fs::read_to_string(paths.config_file()).unwrap();
        assert!(!text.contains("TempPanelXYZ"), "temporary panel was written: {text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_shipped_plugin_is_off_until_turned_on() {
        let mut p = PluginsConfig::default();
        assert!(p.off().contains(&"asprena.udp".to_string()));
        p.set("asprena.udp", true);
        p.set("mine", false);
        assert_eq!(p.off(), ["mine", "asprena.vrchat"]);
        // Turned off because it crashed.
        p.disabled.push("asprena.udp".into());
        assert!(p.off().contains(&"asprena.udp".to_string()));
        p.set("asprena.udp", true);
        p.set("mine", true);
        assert_eq!(p.off(), ["asprena.vrchat"]);
        p.set("asprena.udp", false);
        assert!(p.added.is_empty() && p.disabled.is_empty());
    }

    #[test]
    fn users_folders_lists_a_shared_folder_once() {
        let dir = store_dir("users-dedup");
        let mut paths = AppPaths::for_test(&dir);
        paths.portable = false;
        paths.config_dir = dir.join(APP_NAME);
        paths.data_dir = dir.join(APP_NAME);
        std::fs::create_dir_all(&paths.config_dir).unwrap();
        assert_eq!(paths.users_folders(), [paths.config_dir.clone()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_profile_as_keeps_the_old_profiles_edits() {
        let mut cfg = Config::default();
        cfg.keyboard.width_m = 1.23;
        assert!(cfg.save_profile_as("Gaming"));
        assert!(cfg.switch_profile("Default"));
        assert!((cfg.keyboard.width_m - 1.23).abs() < 1e-6, "edits stayed with Default");
    }

    #[test]
    fn deleting_the_active_profile_without_a_default_falls_back() {
        let mut cfg = Config::default();
        cfg.profiles.remove("Default");
        cfg.profiles.insert("Work".into(), ProfileSnapshot::default());
        cfg.active_profile = "Work".into();
        cfg.keyboard.width_m = 2.0;
        assert!(cfg.delete_profile("Work"));
        assert_eq!(cfg.active_profile, "Default");
        assert!((cfg.keyboard.width_m - KeyboardConfig::default().width_m).abs() < 1e-6);
        assert!(cfg.profiles.contains_key("Default"));
    }

    #[test]
    fn import_name_avoids_the_active_profile_name() {
        let dir = store_dir("import-active");
        let file = dir.join("Foo.toml");
        std::fs::write(&file, toml::to_string(&ProfileSnapshot::default()).unwrap()).unwrap();
        let mut cfg = Config::default();
        cfg.active_profile = "Foo".into();
        cfg.profiles.remove("Foo");
        assert_eq!(cfg.import_profile(&file).unwrap(), "Foo (2)");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_notice_says_how_the_config_was_recovered() {
        // Clean load: nothing to announce.
        let dir = store_dir("notice-clean");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.config_file(), "version = 7\n").unwrap();
        assert_eq!(ConfigStore::load(paths.clone()).startup_notice, None);
        let _ = std::fs::remove_dir_all(&dir);

        // Damaged primary, good backup.
        let dir = store_dir("notice-backup");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.config_file(), "broken = [\n").unwrap();
        std::fs::write(paths.backup_file(), "version = 7\n").unwrap();
        assert_eq!(
            ConfigStore::load(paths.clone()).startup_notice,
            Some(ConfigLoadNotice::FromBackup {
                dropped: Vec::new(),
                saves_held: false,
                damaged: true,
            })
        );
        let _ = std::fs::remove_dir_all(&dir);

        // Damaged primary, no backup: defaults, and the damaged file was
        // kept aside (so saves are not held).
        let dir = store_dir("notice-defaults");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.config_file(), "broken = [\n").unwrap();
        let store = ConfigStore::load(paths.clone());
        assert_eq!(
            store.startup_notice,
            Some(ConfigLoadNotice::Defaults { saves_held: false })
        );
        assert!(!paths.config_file().exists(), "damaged file moved aside");
        let kept: Vec<_> = std::fs::read_dir(&paths.config_dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains("unreadable"))
            .collect();
        assert_eq!(kept.len(), 1, "{kept:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preserve_corrupt_reports_failure_when_neither_move_nor_copy_works() {
        let dir = store_dir("preserve-fail");
        // No such folder: the rename and the copy both fail.
        let missing = dir.join("no-such-folder").join("config.toml");
        assert!(!preserve_corrupt_stamped(&missing, "20261225-000000", &|from, to| std::fs::rename(from, to)));
        // A second preserved copy in the same second gets its own name.
        let primary = dir.join("config").join("config.toml");
        std::fs::write(&primary, "broken = [\n").unwrap();
        assert!(preserve_corrupt_stamped(&primary, "20261225-000000", &|from, to| std::fs::rename(from, to)));
        std::fs::write(&primary, "broken again = [\n").unwrap();
        assert!(preserve_corrupt_stamped(&primary, "20261225-000000", &|from, to| std::fs::rename(from, to)));
        let names: Vec<_> = std::fs::read_dir(dir.join("config"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().any(|n| n == "config.toml.unreadable-20261225-000000"), "{names:?}");
        assert!(names.iter().any(|n| n == "config.toml.unreadable-20261225-000000-2"), "{names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn unpreservable_damaged_config_holds_saves_but_still_starts() {
        use std::os::unix::fs::PermissionsExt;
        let dir = store_dir("preserve-hold");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.config_file(), "broken = [\n").unwrap();
        std::fs::write(paths.backup_file(), "version = 7\n[general]\nlanguage = \"ja\"\n").unwrap();
        std::fs::set_permissions(&paths.config_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        // Root ignores the mode; only run the assertions where the folder
        // really refuses writes.
        let probe = paths.config_dir.join("probe");
        let writable = std::fs::write(&probe, b"x").is_ok();
        if writable {
            let _ = std::fs::remove_file(&probe);
            std::fs::set_permissions(&paths.config_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let mut store = ConfigStore::load(paths.clone());
        // Started from the backup, but the damaged file is still the only
        // copy, so saving must not overwrite it.
        assert_eq!(store.config.general.language, Language::Ja);
        assert_eq!(
            store.startup_notice,
            Some(ConfigLoadNotice::FromBackup {
                dropped: Vec::new(),
                saves_held: true,
                damaged: true,
            })
        );
        assert!(!store.needs_save());
        assert!(store.save().is_err());
        assert_eq!(std::fs::read_to_string(paths.config_file()).unwrap(), "broken = [\n");
        std::fs::set_permissions(&paths.config_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn one_bad_item_does_not_discard_the_whole_config() {
        let dir = store_dir("salvage-item");
        let paths = AppPaths::for_test(&dir);
        // A type error and an unknown choice, in a file that is valid
        // TOML: only those two items fall back, the rest lives.
        std::fs::write(
            paths.config_file(),
            "version = 7\n[general]\nlanguage = \"ja\"\n[appearance]\nui_scale = \"big\"\nopen_animation = \"spin\"\n[keyboard]\nwidth_m = 0.77\n",
        )
        .unwrap();
        let store = ConfigStore::load(paths.clone());
        assert_eq!(store.config.general.language, Language::Ja, "good items kept");
        assert_eq!(store.config.keyboard.width_m, 0.77);
        assert_eq!(store.config.appearance.ui_scale, AppearanceConfig::default().ui_scale);
        assert_eq!(store.config.appearance.open_animation, PanelAnimation::default());
        match &store.startup_notice {
            Some(ConfigLoadNotice::Salvaged { dropped, saves_held }) => {
                assert!(!saves_held);
                assert!(dropped.iter().any(|d| d == "appearance.ui_scale"), "{dropped:?}");
                assert!(dropped.iter().any(|d| d == "appearance.open_animation"), "{dropped:?}");
                assert_eq!(dropped.len(), 2, "{dropped:?}");
            }
            other => panic!("expected a salvage notice, got {other:?}"),
        }
        assert!(store.needs_save(), "the repaired config is written back");
        // The original was kept aside before any save can replace it.
        assert!(!paths.config_file().exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preserve_corrupt_falls_back_to_a_copy_when_the_move_fails() {
        let dir = store_dir("preserve-copy");
        let primary = dir.join("config").join("config.toml");
        std::fs::write(&primary, "broken = [\n").unwrap();
        let no_rename = |_: &Path, _: &Path| {
            Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "locked"))
        };
        assert!(preserve_corrupt_stamped(&primary, "20261225-000000", &no_rename));
        let copy = dir.join("config").join("config.toml.unreadable-20261225-000000");
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "broken = [\n");
        assert!(primary.exists(), "the copy leaves the damaged file in place");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn salvage_keeps_good_panels_and_profiles() {
        let dir = store_dir("salvage-panels");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(
            paths.config_file(),
            concat!(
                "version = 7\n",
                "panels = [\n",
                "  { id = \"good\", width_m = 2.5 },\n",
                "  { id = \"bad-item\", width_m = \"wide\" },\n",
                "  42,\n",
                "]\n",
                "[profiles.Work]\n",
                "[[profiles.Work.panels]]\nid = \"work\"\n",
                "[profiles.Work.keyboard]\nwidth_m = 0.66\n",
                "[profiles.Broken]\nkeyboard = 3\n",
            ),
        )
        .unwrap();
        let store = ConfigStore::load(paths.clone());
        let ids: Vec<&str> = store.config.panels.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["good", "bad-item"], "the non-table panel alone is dropped");
        assert_eq!(store.config.panels[0].width_m, 2.5);
        assert_eq!(
            store.config.panels[1].width_m,
            PanelConfig::default().width_m,
            "only the bad item fell back"
        );
        assert_eq!(store.config.profiles["Work"].keyboard.width_m, 0.66);
        assert!(
            store.config.profiles.contains_key("Broken"),
            "a profile with one bad section is kept, not discarded"
        );
        match &store.startup_notice {
            Some(ConfigLoadNotice::Salvaged { dropped, .. }) => {
                assert!(dropped.iter().any(|d| d == "panels[1].width_m"), "{dropped:?}");
                assert!(dropped.iter().any(|d| d == "panels[2]"), "{dropped:?}");
                assert!(dropped.iter().any(|d| d == "profiles.Broken.keyboard"), "{dropped:?}");
            }
            other => panic!("expected a salvage notice, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_or_versionless_config_is_damaged_not_defaults() {
        for (name, text) in [("empty", ""), ("no-version", "[general]\nlanguage = \"ja\"\n")] {
            let dir = store_dir(&format!("salvage-{name}"));
            let paths = AppPaths::for_test(&dir);
            std::fs::write(paths.config_file(), text).unwrap();
            std::fs::write(
                paths.backup_file(),
                "version = 7\n[general]\nlanguage = \"ja\"\n[keyboard]\nwidth_m = 0.77\n",
            )
            .unwrap();
            let mut store = ConfigStore::load(paths.clone());
            assert_eq!(store.config.keyboard.width_m, 0.77, "{name}: backup used");
            assert!(matches!(
                store.startup_notice,
                Some(ConfigLoadNotice::FromBackup { .. })
            ));
            // Saving the recovered config must not rotate the empty /
            // version-less file into the backup over the good one.
            std::fs::write(paths.config_file(), text).unwrap();
            store.save().unwrap();
            let backup = std::fs::read_to_string(paths.backup_file()).unwrap();
            assert!(backup.contains("0.77"), "{name}: good backup kept: {backup}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn last_good_copy_is_the_last_resort() {
        let dir = store_dir("salvage-last-good");
        let paths = AppPaths::for_test(&dir);
        // A clean startup writes the last-good copy.
        let clean = "version = 7\n[general]\nlanguage = \"ja\"\n[keyboard]\nwidth_m = 0.77\n";
        std::fs::write(paths.config_file(), clean).unwrap();
        let store = ConfigStore::load(paths.clone());
        assert_eq!(store.startup_notice, None);
        assert_eq!(std::fs::read_to_string(paths.last_good_file()).unwrap(), clean);
        // Same content again: the copy is not rewritten.
        let stamp = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        std::fs::File::options()
            .write(true)
            .open(paths.last_good_file())
            .unwrap()
            .set_modified(stamp)
            .unwrap();
        let _ = ConfigStore::load(paths.clone());
        assert_eq!(
            std::fs::metadata(paths.last_good_file()).unwrap().modified().unwrap(),
            stamp,
            "unchanged last-good copy is not rewritten"
        );
        // Primary and backup both damaged beyond TOML: last-good wins
        // over defaults.
        std::fs::write(paths.config_file(), "broken = [\n").unwrap();
        std::fs::write(paths.backup_file(), "also broken = [\n").unwrap();
        let store = ConfigStore::load(paths.clone());
        assert_eq!(store.config.keyboard.width_m, 0.77);
        assert!(matches!(
            store.startup_notice,
            Some(ConfigLoadNotice::FromLastGood { .. })
        ));
        // Everything damaged: defaults, said out loud.
        std::fs::write(paths.config_file(), "broken = [\n").unwrap();
        std::fs::write(paths.last_good_file(), "broken too = [\n").unwrap();
        let store = ConfigStore::load(paths.clone());
        assert!(matches!(
            store.startup_notice,
            Some(ConfigLoadNotice::Defaults { .. })
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn newer_version_is_not_salvaged_item_by_item() {
        let dir = store_dir("salvage-newer");
        let paths = AppPaths::for_test(&dir);
        // A newer file with one bad item: D2 keeps it untouched and the
        // backup is used, instead of dropping items from a file this
        // build does not fully understand.
        let newer = "version = 99\n[general]\nlanguage = \"ja\"\n[appearance]\nui_scale = \"big\"\n";
        std::fs::write(paths.config_file(), newer).unwrap();
        std::fs::write(paths.backup_file(), "version = 7\n[keyboard]\nwidth_m = 0.77\n").unwrap();
        let mut store = ConfigStore::load(paths.clone());
        assert_eq!(store.config.keyboard.width_m, 0.77, "backup used, newer file not salvaged");
        assert_eq!(
            std::fs::read_to_string(paths.config_file()).unwrap(),
            newer,
            "the newer file is left exactly where it was"
        );
        assert!(store.save().is_err(), "saves are held so it cannot be overwritten");
        assert_eq!(std::fs::read_to_string(paths.config_file()).unwrap(), newer);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reload_does_not_salvage_or_accept_an_empty_file() {
        let dir = store_dir("salvage-reload");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(
            paths.config_file(),
            "version = 7\n[general]\nlanguage = \"ja\"\n[keyboard]\nwidth_m = 0.77\n",
        )
        .unwrap();
        let mut store = ConfigStore::load(paths.clone());
        assert_eq!(store.config.keyboard.width_m, 0.77);
        // One bad item: D1 keeps the running config whole.
        std::fs::write(
            paths.config_file(),
            "version = 7\n[appearance]\nui_scale = \"big\"\n[keyboard]\nwidth_m = 0.55\n",
        )
        .unwrap();
        assert!(!store.reload());
        assert_eq!(store.config.keyboard.width_m, 0.77, "current config kept");
        // An empty file is damaged, not a config full of defaults.
        std::fs::write(paths.config_file(), "").unwrap();
        assert!(!store.reload());
        assert_eq!(store.config.keyboard.width_m, 0.77);
        assert_eq!(store.config.general.language, Language::Ja);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreadable_primary_with_a_backup_does_not_claim_damage() {
        let dir = store_dir("notice-unreadable");
        let paths = AppPaths::for_test(&dir);
        // A folder where config.toml should be: exists, cannot be read.
        std::fs::create_dir_all(paths.config_file()).unwrap();
        std::fs::write(paths.backup_file(), "version = 7\n[general]\nlanguage = \"ja\"\n").unwrap();
        let store = ConfigStore::load(paths.clone());
        assert_eq!(store.config.general.language, Language::Ja);
        assert_eq!(
            store.startup_notice,
            Some(ConfigLoadNotice::FromBackup {
                dropped: Vec::new(),
                saves_held: true,
                damaged: false,
            })
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_successful_reload_clears_the_startup_notice() {
        let dir = store_dir("notice-reload-clear");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.config_file(), "broken = [\n").unwrap();
        std::fs::write(paths.backup_file(), "version = 7\n").unwrap();
        let mut store = ConfigStore::load(paths.clone());
        assert!(store.startup_notice.is_some());
        std::fs::write(paths.config_file(), "version = 7\n").unwrap();
        assert!(store.reload());
        assert_eq!(store.startup_notice, None);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn fallback_edges_still_say_what_happened() {
        // No primary, no backup, damaged last-good: defaults, but the
        // notice must not pass as a plain first run.
        let dir = store_dir("fallback-lastgood-damaged");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.last_good_file(), "broken = [\n").unwrap();
        let store = ConfigStore::load(paths.clone());
        assert_eq!(
            store.startup_notice,
            Some(ConfigLoadNotice::Defaults { saves_held: false })
        );
        let _ = std::fs::remove_dir_all(&dir);

        // Unreadable primary, no backup, good last-good: started from
        // last-good without claiming the primary was damaged.
        let dir = store_dir("fallback-unreadable-lastgood");
        let paths = AppPaths::for_test(&dir);
        std::fs::create_dir_all(paths.config_file()).unwrap();
        std::fs::write(
            paths.last_good_file(),
            "version = 7\n[general]\nlanguage = \"ja\"\n",
        )
        .unwrap();
        let store = ConfigStore::load(paths.clone());
        assert_eq!(store.config.general.language, Language::Ja);
        assert_eq!(
            store.startup_notice,
            Some(ConfigLoadNotice::FromLastGood {
                dropped: Vec::new(),
                saves_held: true,
                damaged: false,
            })
        );
        let _ = std::fs::remove_dir_all(&dir);

        // A partly unreadable backup is salvaged item by item, and its
        // original bytes are kept aside before any save can rotate
        // over them.
        let dir = store_dir("fallback-backup-salvaged");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.config_file(), "broken = [\n").unwrap();
        std::fs::write(
            paths.backup_file(),
            "version = 7\n[general]\nlanguage = \"ja\"\n[appearance]\nui_scale = \"big\"\n",
        )
        .unwrap();
        let store = ConfigStore::load(paths.clone());
        assert_eq!(store.config.general.language, Language::Ja);
        match &store.startup_notice {
            Some(ConfigLoadNotice::FromBackup { dropped, damaged, .. }) => {
                assert!(*damaged);
                assert_eq!(dropped, &["appearance.ui_scale".to_string()]);
            }
            other => panic!("expected FromBackup, got {other:?}"),
        }
        assert!(!paths.backup_file().exists(), "original backup kept aside");
        let kept: Vec<_> = std::fs::read_dir(&paths.config_dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("config.toml.bak.unreadable-"))
            .collect();
        assert_eq!(kept.len(), 1, "{kept:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn incomplete_crop_salvages_instead_of_discarding_the_file() {
        let dir = store_dir("salvage-crop");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(
            paths.config_file(),
            "version = 7\n[general]\nlanguage = \"ja\"\n[[panels]]\nid = \"p\"\ncrop = { left = 0.1 }\n",
        )
        .unwrap();
        let store = ConfigStore::load(paths.clone());
        assert_eq!(store.config.general.language, Language::Ja);
        assert_eq!(store.config.panels.len(), 1);
        assert_eq!(store.config.panels[0].crop.left, 0.1);
        match &store.startup_notice {
            Some(ConfigLoadNotice::Salvaged { dropped, .. }) => {
                assert!(dropped.iter().any(|d| d == "panels[0].crop.top"), "{dropped:?}");
                assert_eq!(dropped.len(), 3, "{dropped:?}");
            }
            other => panic!("expected Salvaged, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn odd_versions_and_shapes_are_damaged_not_defaults() {
        for (name, text) in [
            ("version-string", "version = \"7\"\n[general]\nlanguage = \"ja\"\n"),
            ("version-negative", "version = -1\n[general]\nlanguage = \"ja\"\n"),
            ("panels-not-list", "version = 7\npanels = 3\n"),
        ] {
            let dir = store_dir(name);
            let paths = AppPaths::for_test(&dir);
            std::fs::write(paths.config_file(), text).unwrap();
            std::fs::write(
                paths.backup_file(),
                "version = 7\n[keyboard]\nwidth_m = 0.77\n",
            )
            .unwrap();
            let store = ConfigStore::load(paths.clone());
            if name == "panels-not-list" {
                // TOML-readable with one bad item: salvaged, panels default.
                assert!(matches!(
                    store.startup_notice,
                    Some(ConfigLoadNotice::Salvaged { .. })
                ), "{name}: {:?}", store.startup_notice);
            } else {
                assert_eq!(store.config.keyboard.width_m, 0.77, "{name}: backup used");
                assert!(matches!(
                    store.startup_notice,
                    Some(ConfigLoadNotice::FromBackup { damaged: true, .. })
                ), "{name}: {:?}", store.startup_notice);
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
        // An integer where a float belongs still reads whole.
        let dir = store_dir("integer-float");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.config_file(), "version = 7\n[keyboard]\nwidth_m = 1\n").unwrap();
        let store = ConfigStore::load(paths.clone());
        assert_eq!(store.config.keyboard.width_m, 1.0);
        assert_eq!(store.startup_notice, None);
        let _ = std::fs::remove_dir_all(&dir);
        // Both wrist_menu and its old alias watch: the new name wins,
        // the alias is counted as dropped.
        let dir = store_dir("salvage-alias");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(
            paths.config_file(),
            "version = 7\n[wrist_menu]\nenabled = true\n[watch]\nenabled = false\n",
        )
        .unwrap();
        let store = ConfigStore::load(paths.clone());
        assert!(store.config.wrist_menu.enabled);
        match &store.startup_notice {
            Some(ConfigLoadNotice::Salvaged { dropped, .. }) => {
                assert!(dropped.iter().any(|d| d == "watch"), "{dropped:?}");
            }
            other => panic!("expected Salvaged, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_never_rotates_a_partly_unreadable_primary_into_the_backup() {
        let dir = store_dir("save-rotation-salvage");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.config_file(), "version = 7\n").unwrap();
        std::fs::write(
            paths.backup_file(),
            "version = 7\n[keyboard]\nwidth_m = 0.77\n",
        )
        .unwrap();
        let mut store = ConfigStore::load(paths.clone());
        // The file on disk becomes partly unreadable before the save.
        std::fs::write(
            paths.config_file(),
            "version = 7\n[appearance]\nui_scale = \"big\"\n",
        )
        .unwrap();
        store.save().unwrap();
        let backup = std::fs::read_to_string(paths.backup_file()).unwrap();
        assert!(backup.contains("0.77"), "good backup kept: {backup}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn last_good_is_only_written_on_a_clean_startup() {
        let sentinel = "version = 7\n[keyboard]\nwidth_m = 0.66\n";
        // Salvaged startup: last-good untouched.
        let dir = store_dir("lastgood-salvaged");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.last_good_file(), sentinel).unwrap();
        std::fs::write(
            paths.config_file(),
            "version = 7\n[appearance]\nui_scale = \"big\"\n",
        )
        .unwrap();
        let _ = ConfigStore::load(paths.clone());
        assert_eq!(std::fs::read_to_string(paths.last_good_file()).unwrap(), sentinel);
        let _ = std::fs::remove_dir_all(&dir);
        // Newer-version startup: last-good untouched (D2).
        let dir = store_dir("lastgood-newer");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.last_good_file(), sentinel).unwrap();
        std::fs::write(paths.config_file(), "version = 99\n").unwrap();
        let _ = ConfigStore::load(paths.clone());
        assert_eq!(std::fs::read_to_string(paths.last_good_file()).unwrap(), sentinel);
        let _ = std::fs::remove_dir_all(&dir);
        // Reload: last-good untouched even when the file reads cleanly.
        let dir = store_dir("lastgood-reload");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(paths.config_file(), "version = 7\n").unwrap();
        let mut store = ConfigStore::load(paths.clone());
        std::fs::write(paths.last_good_file(), sentinel).unwrap();
        std::fs::write(
            paths.config_file(),
            "version = 7\n[keyboard]\nwidth_m = 0.55\n",
        )
        .unwrap();
        assert!(store.reload());
        assert_eq!(std::fs::read_to_string(paths.last_good_file()).unwrap(), sentinel);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reload_of_a_newer_unreadable_file_keeps_everything() {
        let dir = store_dir("reload-newer");
        let paths = AppPaths::for_test(&dir);
        std::fs::write(
            paths.config_file(),
            "version = 7\n[keyboard]\nwidth_m = 0.77\n",
        )
        .unwrap();
        let mut store = ConfigStore::load(paths.clone());
        let newer = "version = 99\n[appearance]\nui_scale = \"big\"\n";
        std::fs::write(paths.config_file(), newer).unwrap();
        assert!(!store.reload());
        assert_eq!(store.config.keyboard.width_m, 0.77);
        assert_eq!(std::fs::read_to_string(paths.config_file()).unwrap(), newer);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn elevated_linked_folder_holds_saves_and_skips_last_good() {
        // D5: while elevated, a linked config folder is refused. A
        // salvaged config that cannot be kept aside holds saves and
        // leaves the original bytes in place; a clean config starts
        // but writes no last-good through the link.
        let dir = store_dir("linked-elevated");
        let real = dir.join("real");
        std::fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, dir.join("config-link")).unwrap();
        let mut paths = AppPaths::for_test(&dir);
        paths.config_dir = dir.join("config-link");
        std::fs::write(
            real.join("config.toml"),
            "version = 7\n[general]\nlanguage = \"ja\"\n[appearance]\nui_scale = \"big\"\n",
        )
        .unwrap();
        let mut store = ConfigStore::load_guarded(paths.clone(), true);
        assert_eq!(store.config.general.language, Language::Ja, "still starts");
        assert!(matches!(
            store.startup_notice,
            Some(ConfigLoadNotice::Salvaged { saves_held: true, .. })
        ), "{:?}", store.startup_notice);
        assert!(!store.needs_save());
        assert!(store.save().is_err());
        assert!(
            std::fs::read_to_string(real.join("config.toml")).unwrap().contains("big"),
            "original not overwritten"
        );
        // Clean config through the same link: no last-good written.
        std::fs::write(real.join("config.toml"), "version = 7\n").unwrap();
        let store = ConfigStore::load_guarded(paths.clone(), true);
        assert_eq!(store.startup_notice, None);
        assert!(!real.join("config.toml.last-good").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
