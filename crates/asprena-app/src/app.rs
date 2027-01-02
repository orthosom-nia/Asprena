use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Result;
use glam::Vec3;
use asprena_core::config::{
    CaptureSource, Config, ConfigLoadNotice, ConfigStore, Language, PanelConfig, ProfileSnapshot,
    MAX_PANELS,
};
use asprena_core::i18n::tr;
use asprena_core::math::{pose_inverse, pose_to_array, DoubleTap, Pose};
use asprena_core::notifications::NotificationKind;
use asprena_gui::{xy, Button, Color, Event, Hand as Pointing, Key, Modifiers, Xy};

use crate::capture::CaptureManager;
use crate::deck::DeckRt;
use crate::render::d3d11::D3d11Renderer;
use crate::render::SurfaceRenderer;
use crate::services::{resolve_sound, MediaCommand, PollService, SoundService};
use crate::state::{AppState, CaptureStatus, KeyTarget, SurfaceId, UiAction, VrStatus};
use crate::ui::surface::Surface;
use crate::vr::{MockVr, OpenVr, VrBackend, VrFrame};

/// What the desktop window shows. ASPRENA_PREVIEW=keyboard|wrist_menu: a VR surface (for
/// checking layouts without a headset).
fn desktop_screen() -> SurfaceId {
    match std::env::var("ASPRENA_PREVIEW").as_deref() {
        Ok("keyboard") => SurfaceId::Keyboard,
        Ok("wrist_menu") => SurfaceId::WristMenu,
        _ => SurfaceId::Desktop,
    }
}

/// The startup config-recovery notice, short and in the config's
/// language. Details (parse errors, item names, file names) stay in the
/// log and `load_warning`; in VR only what happened to the settings
/// matters, so dropped items are a count, not a list.
fn config_notice_text(notice: &ConfigLoadNotice, language: Language) -> String {
    let ja = language == Language::Ja;
    // Items that fell back to defaults, appended where a copy was used.
    let dropped_note = |dropped: &[String]| -> String {
        if dropped.is_empty() {
            String::new()
        } else if ja {
            format!("。読めなかった{}項目は初期値です", dropped.len())
        } else {
            format!(". {} unreadable items are at their defaults", dropped.len())
        }
    };
    let (mut text, saves_held) = match notice {
        ConfigLoadNotice::Salvaged { dropped, saves_held } => (
            if ja {
                format!(
                    "設定の一部が読めなかったため、その項目だけ初期値で起動しました（{}項目）",
                    dropped.len()
                )
            } else {
                format!(
                    "Some settings could not be read, so only those items started at their defaults ({} items)",
                    dropped.len()
                )
            },
            *saves_held,
        ),
        ConfigLoadNotice::FromBackup { dropped, saves_held, damaged } => {
            let mut text = match (ja, damaged) {
                (true, true) => "設定ファイルが壊れていたため、前の設定で起動しました".to_string(),
                (true, false) => "前の設定で起動しました".to_string(),
                (false, true) => {
                    "The settings file was damaged, so Asprena started with your previous settings"
                        .to_string()
                }
                (false, false) => "Asprena started with your previous settings".to_string(),
            };
            text.push_str(&dropped_note(dropped));
            (text, *saves_held)
        }
        ConfigLoadNotice::FromLastGood { dropped, saves_held, damaged } => {
            let mut text = match (ja, damaged) {
                (true, true) => {
                    "設定ファイルが壊れていたため、前回起動時の設定で起動しました".to_string()
                }
                (true, false) => "前回起動時の設定で起動しました".to_string(),
                (false, true) => {
                    "The settings file was damaged, so Asprena started with the settings from the last clean startup"
                        .to_string()
                }
                (false, false) => {
                    "Asprena started with the settings from the last clean startup".to_string()
                }
            };
            text.push_str(&dropped_note(dropped));
            (text, *saves_held)
        }
        ConfigLoadNotice::Defaults { saves_held } => (
            if ja {
                "設定ファイルが壊れていたため、初期設定で起動しました".to_string()
            } else {
                "The settings file was damaged, so Asprena started with the default settings"
                    .to_string()
            },
            *saves_held,
        ),
        ConfigLoadNotice::Unreadable => (
            if ja {
                "設定ファイルが読めなかったため、初期設定で起動しました。保存は止めています"
                    .to_string()
            } else {
                "The settings file could not be read, so Asprena started with the default settings. Changes are not saved"
                    .to_string()
            },
            false,
        ),
        ConfigLoadNotice::NewerVersion { saves_held } => (
            if ja {
                "設定ファイルは新しい版のため、そのまま残しています".to_string()
            } else {
                "The settings file is from a newer version and is left as it is".to_string()
            },
            *saves_held,
        ),
    };
    if saves_held {
        text.push_str(if ja {
            "。保存は止めています"
        } else {
            ". Changes are not saved"
        });
    }
    text
}

/// The startup notice is shown only once VR is actually visible:
/// connected and the headset out of standby (or the no-VR smoke render).
fn config_notice_visible(vr_live: bool, hmd_standby: bool, render_without_vr: bool) -> bool {
    (vr_live && !hmd_standby) || render_without_vr
}

pub struct App {
    pub state: AppState,
    pub surfaces: HashMap<SurfaceId, Surface>,
    pub own_ui: crate::ui::own::OwnUi,
    pub renderer: D3d11Renderer,
    pub capture: CaptureManager,
    /// A plugin approval asked of UAC: plugin id, the SHA-256 shown, when asked.
    /// An approval (Some(sha)) or revoke (None) asked of UAC: (plugin id, the approved
    /// SHA-256 to wait for, since).
    approval_wait: Option<(String, Option<String>, Instant)>,
    approval_tick: u128,
    /// DLL plugins (C ABI).
    pub dll_plugins: crate::dllplugin::Plugins,
    /// Controller bindings for plugin actions (plugin-bindings.toml).
    pub input_bindings: crate::input_bindings::InputBindings,
    /// The plugins' actions as last copied, and the change count they were copied at.
    plugin_actions: (Option<u64>, Vec<(String, String, String, String)>),
    /// Change count of `dll_plugins.views()` last copied into `state.plugins`.
    plugin_views_gen: Option<u64>,
    /// The hidden Konami code's effect while it runs.
    konami: Option<crate::konami::Effect>,
    pub vr: Option<OpenVr>,
    hmd_standby: bool,
    pub mock_vr: MockVr,
    pub config_store: ConfigStore,
    /// How the config had to be recovered at startup, shown once VR is
    /// visible (a toast in `App::new` can expire before the headset is
    /// on). Shown with notifications off too: it goes through the
    /// journal's flash, not the notification setting.
    pending_config_notice: Option<ConfigLoadNotice>,
    /// Last SteamVR auto-launch value sent to OpenVR for the current session.
    applied_auto_launch: Option<bool>,
    /// Whether the look at sign-in is in the Windows Run key. None at the start: the first
    /// save writes it, so a copy that was moved gets its new path in there.
    applied_sign_in_check: Option<bool>,
    pub platform: crate::platform::Platform,
    pub running: bool,
    pub last_tick: Instant,
    /// Time per stage of the frame (only with ASPRENA_PROFILE=1).
    pub prof: crate::profile::Profile,
    pub last_sources: Instant,
    sources_shown: bool,
    /// When a closed window was last looked for (see `find_closed_windows`).
    looked_for_windows: Instant,
    pub last_desktop: Instant,
    pub toggle_tap: DoubleTap,
    /// When a button that can open something was last down (see `loop_fps`).
    pressed_at: Option<Instant>,
    /// X touched + right stick pressed twice: keyboard.
    kb_stick_tap: DoubleTap,
    last_kb_stick: bool,
    /// Keyboard was open last tick (to spot it opening).
    kb_was_open: bool,
    /// Trigger and grip of the left and the right hand kept from the game because it
    /// points at Asprena.
    point_block: [bool; 2],
    /// Whose the left and the right stick are, the game's or Asprena's.
    pub stick_owner: [crate::vr::StickOwner; 2],
    /// The running VR game: process id and name.
    scene: Option<(u32, String)>,
    pub assets: PathBuf,
    pub dirty_save: Instant,
    pub frame_counter: u64,
    pub deck: DeckRt,
    pub sound: SoundService,
    /// Background 1 s poller for media sessions and CPU/GPU load (started lazily).
    pub poll: PollService,
    /// Windows notifications (setting "listen_desktop"), started lazily in VR when enabled.
    win_notes: Option<crate::winnotify::WinNotifications>,
    /// The VR game's figures (frame rate, GPU time), read from SteamVR
    /// about once a second while a view shows them.
    game: asprena_core::stats::GameTracker,
    game_frames: Vec<asprena_core::stats::GameFrame>,
    game_read_at: Option<Instant>,
    /// An open file or folder picker, and what its answer is for.
    picking: Option<std::sync::mpsc::Receiver<Option<String>>>,
    /// Decoded plugin notification icons by path.
    pub icon_cache: HashMap<String, Option<(Vec<u8>, (u32, u32))>>,
    pub desktop_repaint_at: Option<Instant>,
    pub desktop_dirty: bool,
    /// Render VR surfaces even without SteamVR (smoke test).
    pub render_without_vr: bool,
    pub last_unread: usize,
    pub last_vr_attempt: Instant,
    /// When "Test haptics" was pressed. Both hands shake a little later: the press itself shakes
    /// one of them, and the two would run together.
    haptic_test: Option<Instant>,
    /// SteamVR connection in progress on a worker thread (VR_Init can take
    /// seconds; doing it here froze the desktop window).
    vr_pending: Option<std::sync::mpsc::Receiver<anyhow::Result<SendVr>>>,
    /// vrserver.exe while connected: SteamVR that crashes sends no Quit.
    vr_watch: Option<crate::platform::ProcessWatch>,
    /// An install waiting for UAC and the installer (install.rs), and
    /// whether admin mode is to be turned on with it.
    install_job: Option<(std::thread::JoinHandle<anyhow::Result<u32>>, bool)>,
    /// Looking for an update, and the process that puts one in (update.rs).
    update_look: Option<UpdateLook>,
    update_job: Option<std::thread::JoinHandle<anyhow::Result<u32>>>,
    update_next: Option<Instant>,
    /// An update was downloaded that a person has to put in: the window opens once SteamVR is closed.
    offer_update: bool,
    /// Started at sign-in only to offer an update: closing the window ends Asprena.
    only_for_update: bool,
    /// After a lost GPU device whose new one failed: when to try again.
    gpu_retry_at: Option<Instant>,
    last_vr_error: String,
    pub last_mouse: Xy,
    /// The UAC helper (installed separately), and the panel added for a
    /// prompt when no visible panel shows its monitor.
    uac: crate::uac::UacClient,
    pub(crate) uac_panel: Option<String>,
    /// Which plugin opened each plugin panel, by panel name: a re-open
    /// under a name in use is an update only from the same plugin.
    plugin_panel_owners: HashMap<String, String>,
    /// Counts panels the user added, so a new panel's id cannot repeat
    /// one handed out earlier in the run (same millisecond, same count).
    next_panel_seq: u64,
}

impl App {
    pub fn new(
        platform: crate::platform::Platform,
        renderer: D3d11Renderer,
        capture: CaptureManager,
        config_store: ConfigStore,
        assets: PathBuf,
    ) -> Result<Self> {
        let cfg = config_store.config.clone();
        let pending_config_notice = config_store.startup_notice.clone();
        let mut state = AppState::new(
            cfg.clone(),
            config_store.paths.clone(),
            config_store.load_warning.clone(),
        );
        state.sources = capture.sources(cfg.capture.include_own_windows);
        state.tie_monitors();
        // The version that runs first decides the kind of updates; a later one does not change it.
        if state.cfg.general.update_channel.is_none() {
            state.cfg.general.update_channel = Some(crate::update::channel(&state.cfg.general));
            state.mark_dirty();
        }
        state.platform.os = os_version();
        state.platform.gpu = "Direct3D 11".into();
        state.vr = VrStatus::Waiting;
        state.keyboard.jis_hardware = crate::platform::japanese_keyboard();
        let mut dll_plugins = crate::dllplugin::Plugins::new(Some(config_store.paths.config_dir.clone()));
        // Plugins draw with the renderer's device (filters get its textures).
        dll_plugins.set_device(renderer.device());
        // Admin mode: only approved plugins (approval.rs); plugins beside an exe under
        // Program Files are trusted as they are.
        let mut trusted = crate::plugin_dirs::beside_exe(&config_store.paths);
        if crate::elevation::is_elevated() {
            trusted.retain(|d| crate::approval::in_program_files(d));
            dll_plugins.set_admin(trusted);
        } else {
            // Normal mode: a new or changed plugin waits until the user allows it (no UAC);
            // the plugins shipped beside the exe run as they are.
            dll_plugins.set_user_gate(config_store.paths.config_dir.clone(), trusted);
        }
        // A plugin that closed Asprena twice within a day is turned off before loading.
        crate::dllplugin::crash::install(&config_store.paths.config_dir);
        let mut crashed = Vec::new();
        for id in crate::dllplugin::crash::take_offenders(&config_store.paths.config_dir) {
            if !state.cfg.plugins.disabled.contains(&id) {
                state.cfg.plugins.disabled.push(id.clone());
                crashed.push(id);
            }
        }
        if !crashed.is_empty() {
            state.mark_dirty();
        }
        dll_plugins.all_off = !state.cfg.plugins.enabled;
        dll_plugins.load_dirs(&crate::plugin_dirs::plugin_dirs(&config_store.paths), &state.cfg.plugins.off());
        for id in &crashed {
            let name = dll_plugins.not_running.iter().find(|p| &p.id == id).map(|p| p.name.clone()).unwrap_or_else(|| id.clone());
            let (title, body) = if state.language == Language::Ja {
                ("プラグインを止めました".to_string(), format!("「{name}」が Asprena を何度も落としたので止めました。設定 ＞ プラグイン でオンに戻せます。"))
            } else {
                ("Plugin turned off".to_string(), format!("{name} closed Asprena more than once, so it was turned off. Turn it on again in Settings > Plugins."))
            };
            state.toast(title, body, NotificationKind::Warning);
        }
        let mut plugin_views = dll_plugins.views();
        if !state.cfg.plugins.enabled {
            crate::dllplugin::keep_in_view(&mut plugin_views, Vec::new(), &state.cfg.plugins.off());
        }
        let plugin_views_gen = Some(dll_plugins.views_changed());
        let mut app = Self {
            state,
            surfaces: HashMap::new(),
            own_ui: crate::ui::own::OwnUi::default(),
            renderer,
            capture,
            approval_wait: None,
            approval_tick: 0,
            dll_plugins,
            input_bindings: crate::input_bindings::InputBindings::new(Some(config_store.paths.config_dir.clone())),
            plugin_actions: (None, Vec::new()),
            plugin_views_gen,
            konami: None,
            vr: None,
            hmd_standby: false,
            mock_vr: MockVr::new(),
            config_store,
            pending_config_notice,
            applied_auto_launch: None,
            applied_sign_in_check: None,
            offer_update: false,
            only_for_update: false,
            platform,
            running: true,
            install_job: None,
            update_look: None,
            update_job: None,
            update_next: None,
            last_tick: Instant::now(),
            prof: crate::profile::Profile::from_env(),
            last_sources: Instant::now(),
            sources_shown: true,
            looked_for_windows: Instant::now(),
            last_desktop: Instant::now(),
            toggle_tap: DoubleTap::new(cfg.input.double_press_ms),
            pressed_at: None,
            kb_stick_tap: DoubleTap::new(cfg.input.double_press_ms.max(400)),
            last_kb_stick: false,
            kb_was_open: false,
            point_block: [false; 2],
            stick_owner: Default::default(),
            scene: None,
            assets,
            dirty_save: Instant::now(),
            frame_counter: 0,
            deck: DeckRt::default(),
            sound: SoundService::start(),
            poll: PollService::new(),
            win_notes: None,
            game: Default::default(),
            game_frames: Vec::new(),
            game_read_at: None,
            picking: None,
            icon_cache: HashMap::new(),
            desktop_repaint_at: None,
            desktop_dirty: true,
            render_without_vr: false,
            last_unread: 0,
            last_vr_attempt: Instant::now(),
            haptic_test: None,
            vr_pending: None,
            vr_watch: None,
            gpu_retry_at: None,
            last_vr_error: String::new(),
            last_mouse: Xy::ZERO,
            uac: crate::uac::UacClient::new(),
            uac_panel: None,
            plugin_panel_owners: HashMap::new(),
            next_panel_seq: 0,
        };
        app.state.plugins = plugin_views;
        // Overlays always start hidden; double X (or the wrist menu) shows
        // them, with the keyboard as it was when Asprena last ran.
        app.state.deck_visible = false;
        app.state.hidden_open = Some(cfg.keyboard_open);
        // A recovered config is announced in `tick`, once VR is visible:
        // a toast here can expire before the headset is on, and the
        // notification setting must not silence it.
        // Connect only to a SteamVR that already runs: connecting starts
        // SteamVR otherwise.
        if std::env::var_os("ASPRENA_NO_VR").is_some() {
            app.state.vr = VrStatus::Mock;
            app.state.platform.steamvr = "VR disabled by --no-vr".into();
        } else if crate::platform::process_running("vrserver.exe") {
            app.request_vr();
        } else {
            app.state.vr = VrStatus::Mock;
            app.state.platform.steamvr = "Waiting for SteamVR".into();
            log::info!("SteamVR is not running; waiting for it");
        }
        if app.state.dirty || app.config_store.needs_save() {
            app.save_config();
            app.state.dirty = false;
            app.dirty_save = Instant::now();
        }
        Ok(app)
    }

    pub fn platform_mut(&mut self) -> &mut crate::platform::Platform {
        &mut self.platform
    }

    /// Starts connecting to SteamVR on a worker thread; `poll_vr_connect`
    /// picks up the result.
    fn request_vr(&mut self) {
        if std::env::var_os("ASPRENA_NO_VR").is_some() {
            self.state.vr = VrStatus::Mock;
            self.state.platform.steamvr = "VR disabled by --no-vr".into();
            return;
        }
        if self.vr_pending.is_some() || self.vr.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("asprena-vr-connect".into())
            .spawn(move || {
                let _ = tx.send(OpenVr::init().map(SendVr));
            });
        if spawned.is_ok() {
            self.vr_pending = Some(rx);
        }
    }

    fn poll_vr_connect(&mut self) {
        let Some(rx) = &self.vr_pending else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Err(anyhow::anyhow!("VR connection thread ended"))
            }
        };
        self.vr_pending = None;
        self.last_vr_attempt = Instant::now();
        match result {
            Ok(SendVr(mut vr)) => {
                log::info!("SteamVR connected");
                if let Some(actions) = manifest_path(&self.assets, "actions/actions.json") {
                    if let Err(e) = vr.set_action_manifest(&actions) {
                        log::warn!("action manifest: {e}");
                    }
                }
                self.state.vr = VrStatus::Connected;
                self.state.platform.steamvr = "SteamVR connected".into();
                self.state.vr_error = None;
                self.last_vr_error.clear();
                self.vr = Some(vr);
                self.follow_vr_gpu();
                self.vr_watch = crate::platform::ProcessWatch::find("vrserver.exe");
                self.register_manifests();
                if let Some(vr) = self.vr.as_mut().filter(|_| !isolated()) {
                    let want = self.state.cfg.general.start_with_steamvr;
                    vr.set_auto_launch("dev.asprena.overlay", want);
                    self.applied_auto_launch = Some(want);
                }
                self.reset_deck();
                if self.state.cfg.general.show_splash {
                    self.deck.splash = crate::deck::SPLASH_SECS;
                }
            }
            Err(e) => {
                let msg = e.to_string();
                // Logged once per distinct error, not every retry.
                if msg != self.last_vr_error {
                    log::info!("SteamVR unavailable: {msg}");
                    self.last_vr_error = msg.clone();
                }
                self.state.vr = VrStatus::Mock;
                self.state.platform.steamvr = format!("Not connected ({msg})");
                self.state.vr_error = Some(msg);
            }
        }
    }

    fn register_manifests(&mut self) {
        if isolated() {
            return;
        }
        let Some(vr) = &mut self.vr else {
            return;
        };
        if let Some(manifest) = manifest_path(&self.assets, "asprena.vrmanifest") {
            if let Err(e) = vr.register_manifest(&manifest) {
                log::warn!("manifest registration: {e}");
            }
        }
    }

    pub fn tick(&mut self) {
        use crate::profile::Stage;
        self.prof.enter(Stage::Other);
        let now = Instant::now();
        let dt = now
            .duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.0005, 0.25);
        self.last_tick = now;
        self.state.now.move_to(asprena_core::time::LocalTime::now_unix_ms());
        self.frame_counter = self.frame_counter.wrapping_add(1);
        self.poll_install();
        self.poll_update(now);
        // CPU and GPU load, the playing media and the frame figures only mean
        // something in VR: without SteamVR the loop runs slowly on purpose, so
        // nothing is measured (no "dropped" frames counted against a VR budget).
        let live = (self.vr_live() && !self.hmd_standby) || self.render_without_vr;
        if live != self.state.perf_counters.measuring {
            self.state.perf_counters.reset();
            self.state.perf_counters.measuring = live;
        } else if live {
            self.state
                .perf_counters
                .frame(dt, self.loop_fps());
        }
        // Settle a stale wrist-menu page first, so the load poller
        // below reads the page that will actually be drawn.
        self.state.normalize_wrist_extra();
        // CPU and GPU load are only read while a view that shows them is open: the
        // figures in the About tab, or the wrist menu's performance page.
        let load_shown = live
            && ((self.state.settings_tab == crate::state::SettingsTab::About
                && (self.state.settings_open || self.desktop_drawable()))
                || (self.state.wrist_menu_extra == Some(crate::state::WristMenuExtra::Performance)
                    && self.state.wrist_menu_visible()));
        self.poll.set_sysload_wanted(
            self.state.cfg.performance.collect_cpu && load_shown,
            self.state.cfg.performance.collect_gpu && load_shown,
        );
        self.read_game(load_shown && self.vr_live(), now);
        let input_shown = self.state.tutorial.active
            || self.state.settings_tab == crate::state::SettingsTab::Input && (self.state.settings_open || self.desktop_drawable());
        // Closing the settings cancels a binding recording: controller
        // input after that must not silently become a binding.
        if self.input_bindings.recording.is_some() && !self.state.settings_open && !self.desktop_drawable() {
            self.input_bindings.recording = None;
        }
        self.state.steamvr_keeps_from_game = self.vr.as_ref().filter(|_| input_shown).and_then(|vr| vr.global_input_allowed());
        // The playing media only shows in the wrist menu.
        let wrist = &self.state.cfg.wrist_menu;
        self.poll.set_media_active(
            live && wrist.enabled && !matches!(wrist.show_media, asprena_core::config::MediaVisibility::Never),
        );
        (self.state.perf_counters.cpu_percent, self.state.perf_counters.gpu_percent) =
            self.poll.sysload_current();
        self.state.perf_counters.vram = self.poll.vram();
        let now_ms = self.state.now.timestamp_millis();
        self.state.journal.configure_at(
            self.state.cfg.notifications.enabled,
            self.state.cfg.notifications.popup_seconds,
            self.state.cfg.notifications.history_seconds,
            self.state.cfg.notifications.max_history,
            self.state.cfg.notifications.sound,
            now_ms,
        );
        self.state.journal.tick_at(now_ms);
        self.poll_system_state();
        self.remember_keyboard_open();
        if !self.vr_live() {
            // Without SteamVR nothing plays; notifications that came meanwhile
            // do not all sound at once when SteamVR starts.
            self.last_unread = self.state.journal.unread;
        } else if self.state.journal.unread > self.last_unread {
            if self.state.cfg.notifications.sound && self.state.journal.sound {
                self.platform
                    .play_volume("notification", self.state.cfg.effect_volume("notification"));
            }
            self.last_unread = self.state.journal.unread;
        } else if self.state.journal.unread == 0 {
            self.last_unread = 0;
        }
        self.state.sync_panels();
        self.prof.enter(Stage::VrInput);
        self.poll_vr_connect();
        let vr_poll = if self.desktop_drawable() {
            Duration::from_secs(5)
        } else {
            Duration::from_secs(10)
        };
        if self.vr.is_none()
            && self.vr_pending.is_none()
            && self.last_vr_attempt.elapsed() > vr_poll
            && std::env::var_os("ASPRENA_NO_VR").is_none()
        {
            // SteamVR started after us (or restarted): connect again. Only
            // when it already runs, so we never launch SteamVR by ourselves.
            self.last_vr_attempt = Instant::now();
            if crate::platform::process_running("vrserver.exe") {
                self.request_vr();
            } else if self.state.vr_error.is_some() {
                self.state.vr_error = None;
                self.last_vr_error.clear();
                self.state.platform.steamvr = "Waiting for SteamVR".into();
            }
        }
        self.poll_vr();
        self.watch_vr();
        self.show_pending_config_notice();
        self.show_changelog();
        self.prof.enter(Stage::Other);
        self.check_gpu();
        self.apply_uac();
        self.poll_approval();
        self.prof.enter(Stage::Capture);
        self.poll_capture();
        self.prof.enter(Stage::Other);
        if let Some(np) = self.poll.poll_media() {
            self.state.media = np;
        }
        self.prof.enter(Stage::Plugins);
        self.feed_plugins_vr();
        self.dll_plugins.frame();
        if self.dll_plugins.take_settings_request() {
            self.state.settings_open = true;
        }
        self.apply_plugin_panels();
        self.plugin_keyboard();
        self.send_plugin_keys();
        self.plugin_notifications();
        self.stop_failing_plugins();
        self.prof.enter(Stage::Other);
        self.windows_notifications();
        self.poll_pick();
        self.prof.enter(Stage::Layout);
        // The VR surfaces' layout and the lasers: nothing to lay out without SteamVR.
        if !self.desktop_only() {
            self.deck_update(dt);
        }
        if self.state.tutorial.active {
            let holds = self.deck.hands.iter().any(|h| h.grab.is_some());
            self.deck.force_render |= crate::ui::tutorial::follow(&mut self.state, holds, now);
        }
        if self.deck.desktop_button.is_none() {
            self.state.panel_let_go();
        }
        self.process_actions();
        self.update_key_target();
        self.prof.enter(Stage::Other);
        crate::logging::set_write_file(self.state.cfg.general.write_logs);
        if self.own_ui.begin_frame() {
            self.deck.force_render = true;
            self.desktop_dirty = true;
        }
        let settings_shown = self.state.settings_open || self.desktop_drawable();
        let wrist_perf_shown = self.state.wrist_menu_visible()
            && (self.state.wrist_menu_extra == Some(crate::state::WristMenuExtra::Performance)
                || (self.state.wrist_menu_extra == Some(crate::state::WristMenuExtra::Notifications)
                    && !self.state.cfg.wrist_menu.show_notifications));
        if settings_shown || wrist_perf_shown {
            self.state.perf = self.state.perf_counters.snapshot(self.state.panels.len());
        }
        // The plugin list and the bindings are only shown in the settings: kept up to
        // date while the settings can be seen (logs stay live there).
        if settings_shown {
            self.refresh_plugin_views();
            self.refresh_binding_rows();
        }
        // The window list is shown in settings (desktop window or VR) and in the
        // wrist menu's add-panel drawer: refresh on open, then every 3 s while open.
        let sources_shown = self.desktop_drawable()
            || (live
                && (self.state.settings_open
                    || (self.state.wrist_menu_visible()
                        && self.state.wrist_menu_extra
                            == Some(crate::state::WristMenuExtra::AddPanel))));
        if sources_shown
            && (!self.sources_shown || self.last_sources.elapsed() > Duration::from_millis(3000))
        {
            self.state.sources = self.capture.sources(self.state.cfg.capture.include_own_windows);
            self.state.tie_monitors();
            self.last_sources = Instant::now();
        }
        self.sources_shown = sources_shown;
        self.prof.enter(Stage::Submit);
        self.deck_render();
        self.prof.enter(Stage::Desktop);
        self.render_desktop();
        self.prof.enter(Stage::Other);
        self.process_actions();
        self.autosave();
        if self.frame_counter % 60 == 0 {
            let tip = self.tray_tooltip();
            self.platform.set_tray_tooltip(&tip);
        }
        if self.prof.end_frame() {
            let (cap_s, cap_n, cap_b) = self.capture.gpu_usage();
            let (plug_n, plug_b) = self.dll_plugins.gpu_usage();
            let (mut panel_n, mut panel_b) = (0usize, 0u64);
            #[cfg(windows)]
            for p in &self.state.panels {
                if let Some(crate::capture::CaptureFrame::Gpu { width, height, .. }) = &p.capture_frame {
                    panel_n += 1;
                    panel_b += u64::from(*width) * u64::from(*height) * 4;
                }
            }
            log::info!(
                "profile gpu: {} | capture: {} session(s) {} tex {:.1} MB, panels: {} gpu frame(s) {:.1} MB refs, plugins: {} tex {:.1} MB",
                self.renderer.usage(),
                cap_s,
                cap_n,
                cap_b as f64 / 1048576.0,
                panel_n,
                panel_b as f64 / 1048576.0,
                plug_n,
                plug_b as f64 / 1048576.0,
            );
        }
    }

    /// SteamVR crashed or was killed (no Quit event): drop the dead connection
    /// and wait for SteamVR again; the reconnect above picks it up.
    fn watch_vr(&mut self) {
        if self.vr.is_none() || !self.running {
            self.vr_watch = None;
            return;
        }
        if self.vr_watch.is_none() && self.last_vr_attempt.elapsed() > Duration::from_secs(5) {
            self.last_vr_attempt = Instant::now();
            self.vr_watch = crate::platform::ProcessWatch::find("vrserver.exe");
            if self.vr_watch.is_none() && !crate::platform::process_running("vrserver.exe") {
                log::warn!("SteamVR (vrserver.exe) is gone without a Quit; reconnecting when it is back");
                self.drop_vr();
            }
            return;
        }
        if self.vr_watch.as_ref().is_some_and(|w| !w.alive()) {
            log::warn!("SteamVR (vrserver.exe) ended without a Quit; reconnecting when it is back");
            self.drop_vr();
        }
    }

    /// The VR game's figures from SteamVR's compositor, about once a second while `shown`;
    /// otherwise nothing is read and nothing is kept.
    fn read_game(&mut self, shown: bool, now: Instant) {
        if !shown || self.vr.is_none() {
            if self.game_read_at.take().is_some() {
                self.game.clear();
                self.game_frames = Vec::new();
                if let Some(vr) = self.vr.as_mut() {
                    vr.forget_game_frames();
                }
                self.state.perf_counters.game = Default::default();
            }
            return;
        }
        let Some(vr) = self.vr.as_mut() else { return };
        if self.game_read_at.is_some_and(|at| now.duration_since(at) < Duration::from_secs(1)) {
            return;
        }
        self.game_read_at = Some(now);
        let has_game = vr.scene_process_id().is_some();
        let newest = if has_game { vr.game_frames(&mut self.game_frames) } else { None };
        let refresh = vr.refresh_hz();
        self.poll.set_vr_gpu(vr.adapter_luid());
        self.state.perf_counters.game = self.game.update(newest, &self.game_frames, refresh, has_game);
    }

    /// True while SteamVR is really connected. Without it Asprena runs on a
    /// stand-in VR (MockVr) so the settings can be changed, and nothing should
    /// act for real: no sounds, no mouse or keys, no UAC panel.
    pub fn vr_live(&self) -> bool {
        self.vr.is_some() && self.state.vr == VrStatus::Connected
    }

    /// Shows the startup config-recovery notice once VR is actually
    /// visible (connected and the headset not in standby), even with
    /// notifications off: the journal's flash bypasses that setting.
    /// Until then it stays pending, however long SteamVR takes to start.
    fn show_pending_config_notice(&mut self) {
        if self.pending_config_notice.is_none() {
            return;
        }
        if !config_notice_visible(self.vr_live(), self.hmd_standby, self.render_without_vr) {
            return;
        }
        if let Some(notice) = self.pending_config_notice.take() {
            let text = config_notice_text(&notice, self.state.language);
            self.state.journal.flash(&text, 10.0);
        }
    }

    /// After an update: what changed, the first time the window is open. Never by itself in VR.
    /// Someone new does not wait for the window: the version counts as seen before the tutorial ends.
    fn show_changelog(&mut self) {
        if (self.desktop_drawable() || !self.state.cfg.tutorial_done) && self.state.show_changelog_once() {
            self.desktop_dirty = true;
        }
    }

    /// Without SteamVR the loop runs slowly (see `platform::run_message_loop`):
    /// only the desktop window and the tray are in use.
    pub fn desktop_only(&self) -> bool {
        !self.vr_live() && !self.render_without_vr
    }

    /// True while SteamVR is connected and the headset is in standby (taken off, or its stream ended).
    pub fn hmd_standby(&self) -> bool {
        self.vr_live() && self.hmd_standby
    }

    /// The loop runs at the headset's pace. Otherwise nothing needs a frame rate, and it only
    /// wakes for input and for the desktop window.
    pub fn headset_paced(&self) -> bool {
        !self.desktop_only() && !self.hmd_standby()
    }

    /// True while SteamVR is connected and nothing of Asprena moves or is about to: only panels
    /// are shown, if anything (no plugin's screen, no animation, no window on the desktop), and
    /// with one shown, neither hand works Asprena.
    fn nothing_moves(&self) -> bool {
        let s = &self.state;
        let panels = (0..s.cfg.panels.len()).filter(|i| s.panel_on_show(*i)).count();
        self.vr_live()
            && !self.render_without_vr
            && !self.desktop_drawable()
            // The panels of this tick's layout, all of them open.
            && self.deck.specs.len() == panels
            && self.deck.specs.iter().all(|s| matches!(s.id, crate::state::SurfaceId::Panel(_)))
            && self.deck.animator.anims.values().all(|a| a.open && a.shown >= 1.0)
            && (panels == 0 || self.vr.as_ref().is_some_and(|vr| vr.hands_idle) && !self.capture.between_polls())
            && self.deck.plugin_screens.is_empty()
            && self.konami.is_none()
            && self.uac.active_rect().is_none()
            // Opened after this tick's layout: in the specs from the next one.
            && !s.keyboard_open
            && !s.settings_open
            && !s.wrist_menu_visible()
            && s.journal.toasts().is_empty()
    }

    /// How many times a second the loop runs while SteamVR is connected.
    pub fn loop_fps(&self) -> u32 {
        let cfg = &self.state.cfg;
        let still = self.nothing_moves() && !self.just_pressed();
        loop_fps(cfg.performance.target_fps, still.then_some(if self.deck.specs.is_empty() { STILL_FPS } else { cfg.capture.target_fps }))
    }

    /// A button was pressed a moment ago: a second press may follow.
    fn just_pressed(&self) -> bool {
        self.pressed_at.is_some_and(|t| t.elapsed() < AFTER_PRESS.max(self.kb_stick_tap.window + Duration::from_millis(200)))
    }

    /// The GPU device can be lost (driver update or reset, GPU switch); every
    /// draw fails after that. Make a new one and start the captures again.
    fn check_gpu(&mut self) {
        if self.frame_counter % 30 != 0 {
            return;
        }
        let Some(why) = self.renderer.device_lost() else {
            return;
        };
        if self.gpu_retry_at.is_some_and(|t| Instant::now() < t) {
            return;
        }
        log::error!("GPU device lost ({why}); making a new one");
        let (w, h) = self.platform.client_size();
        match self.renderer.rebuild(self.platform.hwnd(), w.max(1), h.max(1)) {
            Ok(()) => {
                self.gpu_retry_at = None;
                self.device_changed();
                log::info!("GPU device made again");
            }
            Err(e) => {
                log::error!("GPU device cannot be made yet: {e}");
                self.gpu_retry_at = Some(Instant::now() + Duration::from_secs(3));
            }
        }
    }

    /// Everything made with the renderer's old device goes, and starts again on the new one.
    fn device_changed(&mut self) {
        let dev = self.renderer.device().clone();
        self.capture.set_device(Some(dev.clone()));
        self.dll_plugins.set_device(&dev);
        for p in &mut self.state.panels {
            p.capture_frame = None;
        }
        // New surfaces draw all of themselves on the new device.
        self.surfaces.clear();
        self.state.wallpaper.forget();
        self.deck.marks.clear();
        self.deck.force_render = true;
        self.desktop_dirty = true;
    }

    /// SteamVR opens the overlays' textures only from a device on the GPU its headset is
    /// on; one made on another GPU is refused (InvalidTexture) and the overlays stay empty.
    /// A laptop with two GPUs can give Asprena the other one, so the renderer moves to
    /// SteamVR's. With one GPU nothing happens.
    fn follow_vr_gpu(&mut self) {
        use crate::render::d3d11::{luid_from_u64, luid_u64};
        let Some(want) = self.vr.as_ref().and_then(|v| v.adapter_luid()) else {
            return;
        };
        let have = self.renderer.adapter_luid().map(luid_u64);
        if have == Some(want) {
            return;
        }
        log::info!("SteamVR draws on GPU {want:#x}, Asprena on {have:#x?}: moving to SteamVR's");
        let (w, h) = self.platform.client_size();
        match self.renderer.move_to(self.platform.hwnd(), w.max(1), h.max(1), luid_from_u64(want)) {
            Ok(()) => {
                self.device_changed();
                match self.renderer.adapter_luid().map(luid_u64) {
                    Some(now) if now == want => log::info!("now drawing on SteamVR's GPU"),
                    now => log::warn!("SteamVR's GPU could not be had (drawing on {now:#x?}); overlays may stay empty"),
                }
            }
            Err(e) => {
                log::warn!("could not move to SteamVR's GPU: {e:#}; overlays may stay empty");
                // The old device stays, but its pictures may be gone: draw them again.
                self.device_changed();
            }
        }
    }

    fn drop_vr(&mut self) {
        self.vr_watch = None;
        self.vr = None;
        self.applied_auto_launch = None;
        self.hmd_standby = false;
        self.reset_deck();
        self.renderer.clear_targets();
        for p in &mut self.state.panels {
            p.capture_frame = None;
        }
        self.state.vr = VrStatus::Mock;
        self.state.platform.steamvr = "Waiting for SteamVR".into();
        self.last_vr_attempt = Instant::now();
    }

    fn poll_vr(&mut self) {
        let polled = self.vr.as_mut().map(|vr| vr.poll());
        let frame = match polled {
            Some(Ok(f)) => {
                self.state.vr = VrStatus::Connected;
                self.hmd_standby = self.vr.as_ref().is_some_and(|vr| vr.hmd_activity().is_standby());
                f
            }
            Some(Err(e)) => {
                log::warn!("vr: {e}");
                let msg = e.to_string();
                self.drop_vr();
                self.state.vr = VrStatus::Error;
                self.state.platform.steamvr = format!("SteamVR error ({msg})");
                self.state.vr_error = Some(msg);
                VrFrame {
                    hmd: Pose::new(Vec3::new(0.0, 1.65, 0.0), glam::Quat::IDENTITY),
                    hmd_valid: true,
                    ..Default::default()
                }
            }
            None if self.render_without_vr => {
                // Smoke test: a stand-in head and two hands so every surface is exercised.
                self.state.vr = VrStatus::Mock;
                self.mock_vr.poll().unwrap_or_default()
            }
            None => {
                // Waiting for SteamVR: a still head and no hands. Hands would only aim
                // rays at panels nobody sees (and could move the mouse).
                if self.state.vr != VrStatus::Error {
                    self.state.vr = VrStatus::Mock;
                }
                VrFrame {
                    hmd: Pose::new(Vec3::new(0.0, 1.65, 0.0), glam::Quat::IDENTITY),
                    hmd_valid: true,
                    ..Default::default()
                }
            }
        };
        if self.haptic_test.is_some_and(|t| t.elapsed() > Duration::from_millis(400)) {
            self.haptic_test = None;
            if let Some(vr) = &mut self.vr {
                for hand in [asprena_core::config::Hand::Left, asprena_core::config::Hand::Right] {
                    vr.haptic(hand, 0.08, 150.0, self.state.cfg.input.vibration_strength);
                }
            }
        }
        self.state.hmd_pose = frame.hmd;
        self.state.hmd_valid = frame.hmd_valid;
        self.state.dashboard_visible = frame.dashboard_visible;
        self.state.left_device = frame.left_device_index;
        self.state.right_device = frame.right_device_index;
        self.state.left_device_pose = frame.left_device_pose;
        self.state.right_device_pose = frame.right_device_pose;
        self.state.controllers = frame.controllers;
        self.state.place_wrist_menu();
        self.state.battery.hmd = frame.input.battery_hmd;
        self.state.battery.left = frame.input.battery_left;
        self.state.battery.right = frame.input.battery_right;
        self.state.vr_input = frame.input.clone();
        if frame.input.pressing() {
            self.pressed_at = Some(Instant::now());
        }
        self.update_wrist_menu_look();
        // Double-tap so a stray press (the button is shared with the game)
        // does not hide everything.
        let shortcuts = self.state.cfg.input.gestures.clone();
        if frame.input.toggle
            && !self.state.last_menu
            && shortcuts.double_tap_toggle_all
            && self.toggle_tap.tap()
        {
            self.toggle_deck();
        }
        self.state.last_menu = frame.input.toggle;
        // Touch X (left hand) and press the right stick in twice: keyboard.
        let stick = frame.input.keyboard_stick;
        if stick && !self.last_kb_stick && shortcuts.x_stick_keyboard {
            if frame.input.left.right_click {
                if self.kb_stick_tap.tap() {
                    self.state.push_action(UiAction::ToggleKeyboard);
                }
            } else {
                self.kb_stick_tap.reset();
            }
        }
        self.last_kb_stick = stick;
        // Bindings for plugin actions (and the hidden Konami code).
        let changed = self.dll_plugins.actions_changed();
        if self.plugin_actions.0 != Some(changed) {
            self.plugin_actions = (Some(changed), self.dll_plugins.action_list());
        }
        for (target, down) in self.input_bindings.update(&frame.input, &self.plugin_actions.1) {
            match target {
                crate::input_bindings::Target::Plugin(p, a) => self.dll_plugins.fire_action(&p, &a, down),
                crate::input_bindings::Target::Konami => {
                    if down {
                        log::info!("konami");
                        self.konami = Some(crate::konami::Effect::start());
                    }
                }
            }
        }
        self.run_konami();
        if frame.should_quit {
            // The OpenVR library also makes a Quit of its own when vrserver dies. A SteamVR
            // that closes is still running at its Quit, or has ended with 0.
            let ended = self.vr_watch.as_ref().and_then(|w| w.exit_code(Duration::from_millis(500)));
            log::info!("SteamVR quit; vrserver exit code {ended:x?}");
            if ended.is_some_and(|code| code != 0) {
                log::warn!("SteamVR (vrserver.exe) crashed; reconnecting when it is back");
                self.drop_vr();
            } else {
                // SteamVR is shutting down: exit so it can close cleanly.
                self.running = false;
            }
        }
    }

    /// Keeps track of the VR game and decides where the keyboard types:
    /// opened while panels are showing it types into the desktop; opened
    /// without panels (or by a plugin) it types into the VR game. A hand's trigger and
    /// grip are taken from the game while it points at Asprena, the keyboard too; off
    /// Asprena it works the game (whose own send and close buttons are often needed
    /// while typing). A stick is taken only where Asprena uses it.
    fn update_key_target(&mut self) {
        let pid = self.vr.as_ref().and_then(|v| v.scene_process_id());
        if pid != self.scene.as_ref().map(|s| s.0) {
            self.scene = pid.map(|p| {
                let name = crate::capture::process_name(p).unwrap_or_default();
                let name = name.strip_suffix(".exe").unwrap_or(&name).to_string();
                log::info!("VR game: {name} (pid {p})");
                (p, name)
            });
            self.state.keyboard.vr_app_name =
                self.scene.as_ref().map(|s| s.1.clone()).filter(|n| !n.is_empty());
        }
        let open = self.state.keyboard_open;
        if open && !self.kb_was_open {
            self.state.keyboard.target = self.default_key_target();
        }
        self.kb_was_open = open;
        // Holding a window: the other hand's trigger pins, locks or closes it.
        let grabbing = self.deck.hands.iter().any(|h| h.grab.is_some());
        // A hand pointing at a panel, the wrist menu or a plugin's screen: its
        // trigger and grip work Asprena only, not the game too. The other hand
        // keeps playing.
        let mut blocked = [crate::vr::Blocked::default(); 2];
        for h in crate::deck::HANDS {
            let i = crate::deck::hidx(h);
            let pointing = self.deck.hands[i].hit.is_some();
            let was = self.point_block[i];
            self.point_block[i] = crate::vr::pointing_block(was, pointing, self.state.vr_input.hand(h));
            if self.point_block[i] != was {
                log::debug!("{h:?} hand {} the game", if was { "back to" } else { "kept from" });
            }
            let uses = self.stick_use(h);
            blocked[i] = crate::vr::Blocked {
                buttons: self.point_block[i] || grabbing,
                stick: self.stick_owner[i].update(uses, self.state.vr_input.hand(h).stick),
            };
        }
        let hands_idle = !grabbing
            && self.deck.hands.iter().all(|h| h.hit.is_none())
            && blocked == [crate::vr::Blocked::default(); 2]
            && !self.just_pressed();
        if let Some(vr) = &mut self.vr {
            // Not before SteamVR was told that the game has its buttons back.
            vr.hands_idle = hands_idle && vr.block_input == [crate::vr::Blocked::default(); 2];
            vr.block_input = if self.state.cfg.input.keep_from_game { blocked } else { Default::default() };
        }
    }

    fn default_key_target(&self) -> KeyTarget {
        if self.deck.kb_session.is_some() || !self.state.deck_visible {
            KeyTarget::VrApp
        } else {
            KeyTarget::Desktop
        }
    }

    /// Before keys go out: when typing into the VR game, bring it to the
    /// front so the keys reach it whatever window was in front.
    fn aim_keys(&mut self) {
        if self.state.keyboard.target != KeyTarget::VrApp {
            return;
        }
        if let Some((pid, _)) = self.scene {
            self.platform.focus_process(pid);
        }
    }

    /// Double X / the wrist menu's eye button: hides everything but the wrist menu,
    /// remembering whether the keyboard was open, and brings
    /// it all back (in front of the current view when that is enabled).
    fn toggle_deck(&mut self) {
        // Opened directly while hidden (tray, a plugin asking for
        // settings) stays open too: see `toggle_deck_state`.
        if self.state.toggle_deck_state() && self.state.cfg.input.summon_to_view {
            self.recenter_deck();
        }
        self.deck.force_render = true;
    }

    /// Saves whether the keyboard is open (a plugin's temporary draft does
    /// not count), so it comes back after a restart.
    fn remember_keyboard_open(&mut self) {
        if self.deck.kb_session.is_some() {
            return;
        }
        let open = if self.state.deck_visible || self.state.keyboard_open {
            self.state.keyboard_open
        } else {
            self.state.hidden_open.unwrap_or(false)
        };
        if open != self.state.cfg.keyboard_open {
            self.state.cfg.keyboard_open = open;
            self.state.mark_dirty();
        }
    }

    /// Windows state the UI mirrors: Caps Lock (key labels, only while the
    /// keyboard is open), the desktop accent colour (only while "use the
    /// desktop accent" is on) and the system dark/light choice (only while
    /// the theme follows the system); the last two are checked every 2 s.
    fn poll_system_state(&mut self) {
        if self.state.keyboard_open {
            let caps = crate::platform::caps_lock();
            if caps != self.state.keyboard.caps_lock {
                self.state.keyboard.caps_lock = caps;
                self.deck.force_render = true;
            }
        }
        let want_accent = self.state.cfg.appearance.dynamic_accent;
        let want_dark = self.state.cfg.appearance.theme == asprena_core::theme::ThemeMode::System;
        if !want_accent && self.state.system_accent.take().is_some() {
            self.state.refresh_theme();
            self.deck.force_render = true;
        }
        if !want_accent && !want_dark {
            self.state.accent_polled = None;
            return;
        }
        let now = Instant::now();
        if self
            .state
            .accent_polled
            .map(|t| now.duration_since(t).as_secs_f32() < 2.0)
            .unwrap_or(false)
        {
            return;
        }
        self.state.accent_polled = Some(now);
        let mut changed = false;
        if want_accent {
            let accent = crate::platform::system_accent();
            if accent.is_some() && accent != self.state.system_accent {
                self.state.system_accent = accent;
                changed = true;
            }
        }
        if want_dark {
            if let Some(dark) = crate::platform::system_dark() {
                if dark != self.state.system_dark {
                    self.state.system_dark = dark;
                    changed = true;
                }
            }
        }
        if changed {
            self.state.refresh_theme();
            self.deck.force_render = true;
        }
    }

    fn update_wrist_menu_look(&mut self) {
        let hand = match self.state.cfg.wrist_menu.anchor {
            asprena_core::config::WristMenuAnchor::LeftHand => self.state.left_device_pose,
            asprena_core::config::WristMenuAnchor::RightHand => self.state.right_device_pose,
        };
        let Some(hand) = hand.filter(|_| self.state.cfg.wrist_menu.enabled) else {
            self.state.wrist_menu_look = Default::default();
            return;
        };
        let hmd = self.hmd();
        let world = hand.composed(&self.wrist_menu_local());
        let was = self.state.wrist_menu_look.shown;
        self.state.wrist_menu_look.update(Instant::now(), &hmd, &world);
        if was != self.state.wrist_menu_look.shown {
            self.deck.force_render = true;
        }
    }

    fn hmd(&self) -> Pose {
        if self.state.hmd_valid {
            self.state.hmd_pose
        } else {
            Pose::new(Vec3::new(0.0, 1.65, 0.0), glam::Quat::IDENTITY)
        }
    }

    /// A panel whose window was closed shows it again once its program has opened it anew.
    fn find_closed_windows(&mut self) {
        #[cfg(windows)]
        {
            if self.looked_for_windows.elapsed() < Duration::from_secs(2) {
                return;
            }
            self.looked_for_windows = Instant::now();
            for i in 0..self.state.cfg.panels.len() {
                let p = &self.state.cfg.panels[i];
                // A plugin sees to its own panels.
                if p.temporary || !self.state.panel_on_show(i) || self.capture.error(&p.id).is_none() || !crate::capture::window_gone(&p.source) {
                    continue;
                }
                let taken: Vec<u64> = self.state.cfg.panels.iter().filter_map(|p| match p.source {
                    CaptureSource::Window { hwnd, .. } => Some(hwnd),
                    _ => None,
                }).collect();
                let Some(found) = crate::capture::window_again(&p.source, &taken) else { continue };
                log::info!("the window of {} is open again", p.id);
                if let CaptureSource::Window { hwnd, .. } = &mut self.state.cfg.panels[i].source {
                    *hwnd = found;
                }
                self.state.mark_dirty();
            }
        }
    }

    fn poll_capture(&mut self) {
        // Panels only show in VR: without SteamVR no screen or window is captured
        // (the captures start again when SteamVR connects).
        if !self.vr_live() && !self.render_without_vr {
            let cfg = &self.state.cfg;
            self.capture.sync(&[], |_| true, cfg.capture.test_pattern, cfg.capture.use_wgc, cfg.capture.capture_cursor == asprena_core::config::CaptureCursor::Embedded);
            for p in &mut self.state.panels {
                if p.capture_frame.is_some() || !matches!(p.status, CaptureStatus::Waiting) {
                    p.capture_frame = None;
                    p.status = CaptureStatus::Waiting;
                }
            }
            return;
        }
        if self.hmd_standby {
            // HMD is in standby: stop taking new frames and mark panels hidden so
            // capture sessions close after LET_GO_AFTER if standby lasts.
            let now = Instant::now();
            for p in &mut self.state.panels {
                if p.hidden_since.is_none() {
                    p.hidden_since = Some(now);
                }
            }
            let panels = &self.state.panels;
            let held = |i: usize| {
                panels.get(i).is_none_or(|p| {
                    p.hidden_since
                        .is_none_or(|t| now.duration_since(t) < crate::deck::LET_GO_AFTER)
                })
            };
            let cfg = &self.state.cfg;
            let test = cfg.capture.test_pattern || self.state.panels.is_empty();
            self.capture.sync(
                &cfg.panels,
                held,
                test,
                cfg.capture.use_wgc,
                cfg.capture.capture_cursor == asprena_core::config::CaptureCursor::Embedded,
            );
            return;
        }
        // A panel not shown for a while has its capture closed (Windows stops copying the
        // screen for it); it opens again when the panel shows (the last picture stays until
        // the first new one).
        let now = Instant::now();
        for i in 0..self.state.panels.len() {
            let on = self.state.panel_on_show(i);
            let p = &mut self.state.panels[i];
            match (on, p.hidden_since) {
                (true, _) => p.hidden_since = None,
                (false, None) => p.hidden_since = Some(now),
                (false, Some(_)) => {}
            }
        }
        self.find_closed_windows();
        let panels = &self.state.panels;
        let held = |i: usize| panels.get(i).is_none_or(|p| p.hidden_since.is_none_or(|t| now.duration_since(t) < crate::deck::LET_GO_AFTER));
        let cfg = &self.state.cfg;
        let test = cfg.capture.test_pattern || self.state.panels.is_empty();
        self.capture.taken(cfg.capture.target_fps.max(5));
        self.dll_plugins.filter_keep(&cfg.panels);
        self.capture.sync(&cfg.panels, held, test, cfg.capture.use_wgc, cfg.capture.capture_cursor == asprena_core::config::CaptureCursor::Embedded);
        let fps = cfg.capture.target_fps.max(5);
        let interval = Duration::from_secs_f32(1.0 / fps as f32);
        // While a UAC prompt is up, panels of its monitor show the helper's
        // picture (our own capture gets nothing new then).
        let uac_monitor = self.uac.active_rect().and_then(crate::capture::monitor_at_rect);
        let uac_frame = uac_monitor.as_ref().and_then(|_| self.uac.take_frame());
        for i in 0..self.state.panels.len() {
            if let Some((m, dev)) = &uac_monitor {
                if self.state.cfg.panels.get(i).is_some_and(|p| p.source.matches_monitor(*m, dev)) {
                    if let Some(frame) = &uac_frame {
                        let (w, h) = frame.size();
                        let p = &mut self.state.panels[i];
                        p.set_capture_size(w, h, &self.state.cfg.panels[i]);
                        p.capture_frame = Some(frame.clone());
                        p.status = CaptureStatus::Live { width: w, height: h, fps: fps as f32 };
                        p.frame_counter = p.frame_counter.wrapping_add(1);
                    }
                    continue;
                }
            }
            let tick_now = Instant::now();
            let since = tick_now.saturating_duration_since(self.state.panels[i].last_capture);
            if since < interval {
                if self.state.panel_on_show(i) {
                    self.capture.make_room(&self.state.panels[i].id, interval - since);
                }
                continue;
            }
            // Not on show (the deck hidden and the panel not pinned, turned off, or
            // dashboard-only with the dashboard closed): its picture is only drawn there,
            // so no frame is taken (its last one stays for when it shows again).
            if !self.state.panel_on_show(i) {
                continue;
            }
            self.state.panels[i].last_capture = advance_capture_time(
                self.state.panels[i].last_capture,
                tick_now,
                interval,
            );
            // Borrowed, not copied: this runs for each panel at the capture rate.
            let id = &self.state.panels[i].id;
            match self.capture.poll(id) {
                Some(frame) => {
                    // A plugin may post-process every panel.
                    let frame = if self.dll_plugins.filtering() {
                        let n = self.dll_plugins.panel_id(id);
                        self.dll_plugins.filter_frame(id, n, &frame).unwrap_or(frame)
                    } else {
                        frame
                    };
                    let (w, h) = frame.size();
                    if let (Some(p), Some(cfg)) = (self.state.panels.get_mut(i), self.state.cfg.panels.get(i)) {
                        p.set_capture_size(w, h, cfg);
                        p.capture_frame = Some(frame);
                        p.status = CaptureStatus::Live {
                            width: w,
                            height: h,
                            fps: fps as f32,
                        };
                        p.frame_counter = p.frame_counter.wrapping_add(1);
                    }
                    self.state
                        .perf_counters
                        .capture(interval.as_secs_f32().min(0.1));
                }
                None => {
                    let error = self.capture.error(id).cloned();
                    if let Some(p) = self.state.panels.get_mut(i) {
                        if let Some(error) = error {
                            p.status = CaptureStatus::Error(error);
                        } else if p.capture_frame.is_none() {
                            p.status = CaptureStatus::Waiting;
                        }
                    }
                }
            }
        }
    }

    /// The desktop window is shown and big enough to draw.
    pub fn desktop_drawable(&self) -> bool {
        let (w, h) = self.platform.client_size();
        self.platform.is_visible() && w >= 10 && h >= 10
    }

    fn render_desktop(&mut self) {
        if !self.desktop_drawable() {
            if !self.platform.is_visible() {
                self.renderer.release_swapchain();
            }
            return;
        }
        let (w, h) = self.platform.client_size();
        let recreated = !self.renderer.has_swapchain();
        if recreated {
            if let Err(e) = self.renderer.ensure_swapchain(self.platform.hwnd(), w, h) {
                log::error!("desktop swap chain: {e:#}");
                return;
            }
        }
        // The desktop window only redraws on input, animation or twice a
        // second; it must not cost VR frame time.
        let now = Instant::now();
        // With SteamVR the loop goes at the headset's pace. The window then gets one picture per
        // refresh of its screen, of how things are at the next one: a page that scrolls moves
        // evenly.
        let refresh = if self.headset_paced() { self.platform.refresh() } else { None };
        let taken = refresh.is_none_or(|(last, _)| last > self.last_desktop);
        let wanted = self.desktop_dirty || self.desktop_repaint_at.is_some_and(|t| now >= t);
        let due = recreated || (wanted && taken) || self.last_desktop.elapsed() > Duration::from_millis(500);
        if !due {
            return;
        }
        self.desktop_dirty = false;
        let ahead = refresh.map_or(Duration::ZERO, |(_, next)| next.saturating_duration_since(self.last_tick));
        let now_secs = self.state.now.timestamp_millis() as f64 / 1000.0 + ahead.as_secs_f64();
        let known = self.surfaces.remove(&SurfaceId::Desktop);
        let Some(mut surface) = known.or_else(|| self.own_ui.surface(desktop_screen(), (w, h))) else {
            return;
        };
        surface.size = (w, h);
        let after = surface.build(&mut self.state, &[], now_secs);
        // At the soonest after a frame of 60 a second, or at the next refresh.
        let soonest = if refresh.is_some() { Duration::ZERO } else { Duration::from_millis(16) };
        self.desktop_repaint_at = (after < Duration::from_secs(1)).then(|| Instant::now() + after.max(soonest));
        self.state.wallpaper.upload(&mut self.renderer);
        // While hidden nothing is drawn: ask for all of it each time, so that the first one
        // after it can be seen again draws, also when nothing changes then.
        let there = !recreated && !self.renderer.desktop_occluded();
        let drawn = surface.own.draw("desktop", there, (w, h), 1.0, Color::rgb(4, 4, 6), None, |frame, atlas| {
            self.renderer.render_gui_backbuffer(frame, atlas)
        });
        if let Err(e) = drawn {
            log::error!("desktop render: {e}");
        }
        // Only now, not when it was begun: a refresh in between did not take it.
        self.last_desktop = Instant::now();
        self.surfaces.insert(SurfaceId::Desktop, surface);
    }

    fn process_actions(&mut self) {
        let actions = std::mem::take(&mut self.state.actions);
        for action in actions {
            self.handle_action(action);
            if !self.running {
                // Quit: the rest of the queue is dropped, not run during
                // shutdown (a ResetConfig queued after Quit must not save
                // a default config on the way out). Nothing queues a
                // save-on-quit action; shutdown saves directly.
                break;
            }
        }
    }

    /// The Konami effect: the whole theme in rainbow colours and a tap rhythm, then the
    /// theme as it was. Each frame starts from the theme as set, so a change to it during
    /// the effect is kept.
    fn run_konami(&mut self) {
        let Some(effect) = &mut self.konami else { return };
        self.state.refresh_theme();
        let (theme, taps) = effect.frame(&self.state.theme);
        let strength = self.state.cfg.input.vibration_strength;
        if let Some(vr) = &mut self.vr {
            for (len, amp) in taps {
                if strength > 0.0 {
                    for h in [asprena_core::config::Hand::Left, asprena_core::config::Hand::Right] {
                        vr.haptic(h, len, 160.0, (amp * strength).clamp(0.0, 1.0));
                    }
                }
            }
        }
        match theme {
            Some(t) => self.state.theme = t,
            None => self.konami = None,
        }
        self.deck.force_render = true;
    }

    /// The binding list on the settings page (input tab).
    fn refresh_binding_rows(&mut self) {
        use crate::input_bindings::{shared_with_game, target_key, BindError};
        let changed = self.dll_plugins.actions_changed();
        if self.plugin_actions.0 != Some(changed) {
            self.plugin_actions = (Some(changed), self.dll_plugins.action_list());
        }
        let actions = &self.plugin_actions.1;
        let b = &self.input_bindings;
        let rows = actions
            .iter()
            .map(|(plugin, id, name, _)| {
                let key = target_key(plugin, id);
                let binding = b.binding_of(&key);
                let plugin_name = self.state.plugins.iter().find(|p| p.manifest.id == *plugin).map_or(plugin.clone(), |p| p.manifest.name.clone());
                let error = b.error.as_ref().filter(|e| e.0 == key).map(|e| match &e.1 {
                    BindError::Unreadable => "unreadable".to_string(),
                    BindError::Reserved => "reserved".to_string(),
                    BindError::SaveFailed => "save_failed".to_string(),
                    BindError::Taken(other) => {
                        let name = actions.iter().find(|a| target_key(&a.0, &a.1) == *other).map_or(other.clone(), |a| a.2.clone());
                        format!("taken:{name}")
                    }
                });
                crate::state::BindingRow {
                    is_default: !b.file.bindings.contains_key(&key) && !b.file.unbound.contains(&key),
                    default_refused: b.refused.contains(&key),
                    shared_with_game: binding.is_some_and(shared_with_game),
                    binding: binding.map(|x| x.to_string()),
                    plugin: plugin_name,
                    action: if name.is_empty() { id.clone() } else { name.clone() },
                    error,
                    key,
                }
            })
            .collect();
        self.state.binding_rows = rows;
        self.state.binding_recording = b.recording.as_ref().map(|(k, r)| (k.clone(), r.binding().map(|x| x.to_string()).unwrap_or_default()));
    }

    /// The plugins on the settings page.
    /// Approves a plugin as it is now, if it still asks for what the page showed:
    /// in admin mode through UAC (a copy), in normal mode at once.
    fn approve_plugin(&mut self, id: &str) {
        // A hosted plugin: the plugin running it does its own approving.
        if self.dll_plugins.approve_hosted(id) {
            return;
        }
        let Some(n) = self.dll_plugins.not_running.iter().find(|p| p.id == id).cloned() else { return };
        let shown = n.manifest.as_ref().map(|m| (m.id.clone(), m.input_send, m.layout));
        let snap = match crate::approval::hash_folder(&n.dir) {
            Ok(s) => s,
            Err(e) => {
                log::warn!("plugin {id}: cannot approve: {e:#}");
                self.state.status(format!("{}: {e:#}", self.state.t("plugins.approve_none")));
                return;
            }
        };
        let now = crate::dllplugin::Manifest::parse(&snap.manifest).ok().map(|m| (m.id, m.input_send, m.layout));
        if now.is_none() || now != shown {
            let text = self.state.t("plugins.approve_changed").to_string();
            self.state.status(text);
            self.state.push_action(UiAction::ReloadPlugins);
            return;
        }
        if let Some(config) = self.dll_plugins.user_gate_dir().map(std::path::Path::to_path_buf) {
            if let Err(e) = crate::approval::user_approve(&config, &n.dir, &snap) {
                log::warn!("plugin {id}: cannot allow: {e:#}");
                self.state.status(format!("{}: {e:#}", self.state.t("plugins.allow_none")));
                return;
            }
            log::info!("plugin {id}: allowed");
            if let Err(e) = self.dll_plugins.set_enabled(id, true) {
                log::error!("plugin {id}: {e:#}");
            }
            let text = self.state.t("plugins.allow_done").to_string();
            self.state.status(text);
            self.refresh_plugin_views();
            return;
        }
        match crate::approval::request(&n.dir, &snap.sha256) {
            Ok(()) => {
                log::info!("plugin {id}: approval asked");
                self.approval_wait = Some((id.to_string(), Some(snap.sha256), Instant::now()));
                let text = self.state.t("plugins.approve_waiting").to_string();
                self.state.status(text);
            }
            Err(e) => log::warn!("plugin {id}: approval: {e:#}"),
        }
    }

    /// Admin mode: stops a plugin and asks UAC to delete its approved copy.
    fn revoke_plugin(&mut self, id: &str) {
        if !self.dll_plugins.is_admin() {
            return;
        }
        self.dll_plugins.stop_for_revoke(id);
        match crate::approval::request_revoke(id) {
            Ok(()) => {
                log::info!("plugin {id}: revoke asked");
                self.approval_wait = Some((id.to_string(), None, Instant::now()));
                let text = self.state.t("plugins.revoke_waiting").to_string();
                self.state.status(text);
            }
            Err(e) => {
                log::warn!("plugin {id}: revoke: {e:#}");
                self.state.push_action(UiAction::ReloadPlugins);
            }
        }
        self.refresh_plugin_views();
    }

    /// Reloads the plugins once an asked approval (or revoke) is in place; gives up after
    /// 3 minutes.
    fn poll_approval(&mut self) {
        let Some((id, sha, since)) = &self.approval_wait else { return };
        // Only the approval record is read, about once a second.
        let tick = since.elapsed().as_millis() / 1000;
        if tick == self.approval_tick {
            return;
        }
        self.approval_tick = tick;
        let revoke = sha.is_none();
        if crate::approval::approved_sha(id) == *sha {
            log::info!("plugin {id}: {}", if revoke { "approval revoked" } else { "approved" });
            self.approval_wait = None;
            let text = self.state.t(if revoke { "plugins.revoke_done" } else { "plugins.approve_done" }).to_string();
            self.state.status(text);
            self.state.push_action(UiAction::ReloadPlugins);
            return;
        }
        let error = crate::approval::take_error();
        if error.is_some() || since.elapsed() > Duration::from_secs(180) {
            let mut text = self.state.t(if revoke { "plugins.revoke_none" } else { "plugins.approve_none" }).to_string();
            if let Some(e) = error {
                log::warn!("plugin {id}: {e}");
                text = format!("{text}: {e}");
            }
            self.approval_wait = None;
            self.state.status(text);
            if revoke {
                // Still approved: show it as it is (and run it again).
                self.state.push_action(UiAction::ReloadPlugins);
            }
        }
    }

    fn refresh_plugin_views(&mut self) {
        let changed = self.dll_plugins.views_changed();
        if self.plugin_views_gen == Some(changed) {
            return;
        }
        // The selection is an index: keep it on the same plugin when the
        // list is replaced in a different order.
        let selected = self
            .state
            .plugin_selected
            .and_then(|i| self.state.plugins.get(i))
            .map(|p| p.manifest.id.clone());
        let before = std::mem::replace(&mut self.state.plugins, self.dll_plugins.views());
        if !self.state.cfg.plugins.enabled {
            crate::dllplugin::keep_in_view(&mut self.state.plugins, before, &self.state.cfg.plugins.off());
        }
        if let Some(id) = selected {
            self.state.plugin_selected = self.state.plugins.iter().position(|p| p.manifest.id == id);
        }
        self.plugin_views_gen = Some(changed);
    }

    fn handle_action(&mut self, action: UiAction) {
        match action {
            UiAction::ReloadConfig => {
                // A failed reload keeps the config in use (and any unsaved
                // edits): only a replaced config is taken over here.
                let replaced = self.config_store.reload();
                if replaced {
                    self.pending_config_notice = None;
                    self.plugin_panel_owners.clear();
                    self.state.cfg = self.config_store.config.clone();
                    self.state.language = self.state.cfg.general.language;
                    self.state.refresh_theme();
                    self.state.sync_panels();
                    // Unsaved edits are discarded by the reload; a migrated
                    // config is written back as at startup.
                    self.state.dirty = false;
                    if self.config_store.needs_save() {
                        self.save_config();
                    }
                }
                // A warning wins; the reloaded notice only follows a
                // reload that actually replaced the config.
                match self.config_store.load_warning.clone() {
                    Some(warning) => self.state.status(warning),
                    None if replaced => self
                        .state
                        .status(tr(self.state.language, "hud.config_reloaded")),
                    None => {}
                }
            }
            UiAction::ResetConfig => {
                // Everything back to defaults, plugins included (their
                // disabled list is gone, so they are reloaded) -- except
                // the tutorial, the changelog and the install notice, not shown again for a reset, the kind of
                // updates, and admin mode, which is more than a value (a task and a service).
                let (tutorial_done, admin) = (self.state.cfg.tutorial_done, self.state.cfg.general.run_as_admin);
                let changelog_seen = std::mem::take(&mut self.state.cfg.changelog_seen);
                let install_notice_closed = self.state.cfg.install_notice_closed;
                let update_channel = self.state.cfg.general.update_channel;
                self.pending_config_notice = None;
                self.plugin_panel_owners.clear();
                self.state.cfg = Config::default();
                self.state.cfg.general.language = crate::platform::windows_language();
                (self.state.cfg.tutorial_done, self.state.cfg.general.run_as_admin) = (tutorial_done, admin);
                self.state.cfg.changelog_seen = changelog_seen;
                self.state.cfg.install_notice_closed = install_notice_closed;
                self.state.cfg.general.update_channel = update_channel;
                self.state.language = self.state.cfg.general.language;
                self.state.selected_panel = None;
                self.state.plugin_selected = None;
                self.state.binding_drafts.clear();
                self.state.profile_files = None;
                self.state.refresh_theme();
                self.state.sync_panels();
                self.state.mark_dirty();
                self.save_config();
                self.state.push_action(UiAction::ReloadPlugins);
            }
            UiAction::Quit => self.running = false,
            UiAction::SetRunAsAdmin(on) => self.set_run_as_admin(on),
            UiAction::OpenInstall => {
                self.state.install.page = Some(true);
                self.state.install.error = None;
            }
            // `done` stays set on purpose: reopening the install
            // screen shows the finished page again, so Restart is
            // still there after closing without restarting.
            UiAction::CloseInstall => self.state.install.page = None,
            UiAction::CloseInstallNotice => {
                self.state.cfg.install_notice_closed = true;
                self.state.mark_dirty();
            }
            UiAction::Install(admin) => self.start_install(admin),
            UiAction::RestartInstalled => self.restart_installed(),
            UiAction::CheckUpdate => self.look_for_update(self.update_aim()),
            // Also with one waiting: a newer one may be out.
            UiAction::InstallUpdate => self.look_for_update(UpdateAim::Install),
            UiAction::ToggleSettings => self.state.toggle_settings(),
            UiAction::ToggleKeyboard => {
                if self.state.keyboard_open {
                    // Closing wins over a plugin session: ending it first
                    // restored the pre-session state and the flip reopened
                    // a keyboard the user had just closed.
                    self.end_keyboard_session();
                    self.state.set_keyboard_open(false);
                    self.clear_keyboard_held();
                } else {
                    self.state.set_keyboard_open(true);
                }
            }
            UiAction::ToggleDeck => self.toggle_deck(),
            UiAction::ToggleWristMenu => self.state.wrist_menu_open = !self.state.wrist_menu_open,
            UiAction::Recenter => {
                self.recenter_deck();
                self.state.status(tr(self.state.language, "hud.recentered"));
            }
            UiAction::TogglePin(id) => {
                if let Some(p) = self.state.cfg.panel_mut(&id) {
                    p.pinned = !p.pinned;
                    self.state.mark_dirty();
                }
            }
            UiAction::ToggleLock(id) => {
                if let Some(p) = self.state.cfg.panel_mut(&id) {
                    p.locked = !p.locked;
                    self.state.mark_dirty();
                }
            }
            UiAction::RemovePanel(id) => {
                if !self.state.cfg.panels.iter().any(|p| p.id == id)
                    && !self.state.panels.iter().any(|p| p.id == id)
                {
                    return;
                }
                self.dll_plugins.panel_gone(&id);
                self.plugin_panel_owners.remove(&id);
                // One panel: ids are kept unique, and removing every match
                // would take a same-named panel the user did not ask for.
                if let Some(i) = self.state.cfg.panels.iter().position(|p| p.id == id) {
                    self.state.cfg.panels.remove(i);
                }
                if let Some(i) = self.state.panels.iter().position(|p| p.id == id) {
                    self.state.panels.remove(i);
                }
                self.capture.remove(&id);
                if let Some(vr) = &mut self.vr {
                    vr.destroy_overlay(&format!("panel:{id}"));
                }
                self.state.mark_dirty();
            }
            UiAction::AddPanel(source) => self.add_panel(source),
            UiAction::RefreshSources => {
                self.state.sources = self.capture.sources(self.state.cfg.capture.include_own_windows);
                self.state.tie_monitors();
                self.last_sources = Instant::now();
            }
            UiAction::TestNotification => {
                self.state.journal.test_notification();
                // In VR it sounds as every other one does.
                if !self.vr_live() {
                    self.platform.play_volume("notification", self.state.cfg.effect_volume("notification"));
                }
            }
            UiAction::ClearNotifications => self.state.journal.clear(),
            UiAction::DismissToast(id) => self.state.journal.dismiss_toast(id),
            UiAction::TestSound => self
                .platform
                .play_volume("keyboard_type", self.state.cfg.keyboard.sound_volume),
            UiAction::TestHaptics => self.haptic_test = Some(Instant::now()),
            UiAction::SwitchProfile(name) => {
                if name != self.state.cfg.active_profile && self.state.cfg.switch_profile(&name) {
                    self.state.refresh_theme();
                    self.state.sync_panels();
                    self.state.mark_dirty();
                }
            }
            UiAction::SaveProfileAs(name) => {
                if self.state.cfg.save_profile_as(&name) {
                    self.state.mark_dirty();
                }
            }
            UiAction::DeleteProfile(name) => {
                if self.state.cfg.delete_profile(&name) {
                    self.state.refresh_theme();
                    self.state.sync_panels();
                    self.state.mark_dirty();
                }
            }
            UiAction::DuplicateProfile(name) => {
                let new = self.state.cfg.new_profile_name();
                // The active profile's stored snapshot is stale until a
                // switch/save: duplicate the live settings instead.
                let snap = if name == self.state.cfg.active_profile {
                    Some(ProfileSnapshot::capture(&self.state.cfg))
                } else {
                    self.state.cfg.profiles.get(&name).cloned()
                };
                if let Some(snap) = snap {
                    self.state.cfg.profiles.insert(new, snap);
                    self.state.mark_dirty();
                }
            }
            UiAction::ExportProfile => {
                let dir = self.state.paths.config_dir.join("profiles");
                let ja = self.state.language == Language::Ja;
                let msg = match self.state.cfg.export_profile(&dir, crate::elevation::is_elevated()) {
                    Ok(path) => {
                        let file = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                        if self.state.profile_files.is_some() {
                            self.state.profile_files = Some(asprena_core::config::profile_files(&dir));
                        }
                        if ja {
                            format!("書き出しました: profiles\\{file}")
                        } else {
                            format!("Exported: profiles\\{file}")
                        }
                    }
                    Err(e) => {
                        log::warn!("profile export: {e}");
                        if ja { format!("書き出せませんでした: {e}") } else { format!("Export failed: {e}") }
                    }
                };
                self.state.status(msg);
            }
            UiAction::ImportProfile => {
                // Toggle the list of files that can be imported.
                self.state.profile_files = match self.state.profile_files {
                    Some(_) => None,
                    None => Some(asprena_core::config::profile_files(
                        &self.state.paths.config_dir.join("profiles"),
                    )),
                };
            }
            UiAction::ImportProfileFile(path) => {
                let ja = self.state.language == Language::Ja;
                let msg = match self.state.cfg.import_profile(&path) {
                    Ok(name) => {
                        self.state.mark_dirty();
                        self.state.profile_files = None;
                        if ja { format!("読み込みました: {name}") } else { format!("Imported: {name}") }
                    }
                    Err(e) => {
                        log::warn!("profile import {}: {e}", path.display());
                        if ja { format!("読み込めませんでした: {e}") } else { format!("Import failed: {e}") }
                    }
                };
                self.state.status(msg);
            }
            UiAction::OpenConfigFolder => self.platform.open_folder(&self.state.paths.config_dir),
            UiAction::OpenLogFolder => {
                let p = &self.state.paths.log_dir;
                let _ = std::fs::create_dir_all(p);
                self.platform.open_folder(p);
            }
            UiAction::OpenPluginFolder => {
                let p = &self.state.paths.plugin_dir;
                let _ = std::fs::create_dir_all(p);
                self.platform.open_folder(p);
            }
            UiAction::OpenUrl(url) => self.platform.open_url(&url),
            UiAction::OpenWindowsNotificationSettings => {
                self.platform.open_url("ms-settings:notifications")
            }
            UiAction::SetWallpaper => {
                let title = self.state.t("appearance.wallpaper").to_string();
                if self.picking.is_none() {
                    self.picking = Some(crate::pick::pick(&title));
                }
            }
            UiAction::ClearWallpaper => {
                if !self.state.cfg.appearance.wallpaper.is_empty() {
                    self.state.cfg.appearance.wallpaper.clear();
                    self.state.mark_dirty();
                }
            }
            UiAction::ReloadPlugins => {
                self.end_keyboard_session();
                self.dll_plugins.all_off = !self.state.cfg.plugins.enabled;
                self.dll_plugins.reload_all(&crate::plugin_dirs::plugin_dirs(&self.config_store.paths), &self.state.cfg.plugins.off());
                self.refresh_plugin_views();
            }
            UiAction::ApprovePlugin(id) => self.approve_plugin(&id),
            UiAction::RevokePlugin(id) => self.revoke_plugin(&id),
            UiAction::RestartPlugin(id) => {
                if !self.dll_plugins.owns(&id) {
                    return;
                }
                if let Err(e) = self.dll_plugins.reload(&id) {
                    log::error!("plugin {id}: {e:#}");
                }
                self.refresh_plugin_views();
            }
            UiAction::SetPluginEnabled(id, enabled) => {
                // An id no plugin has must not land in the persisted
                // disabled list. (Re-enabling an unknown id that is in
                // the list still cleans it out.)
                if !self.dll_plugins.owns(&id)
                    && !(enabled && self.state.cfg.plugins.disabled.contains(&id))
                {
                    return;
                }
                // A hosted plugin's on/off is kept by the plugin running it, not config.toml.
                if self.dll_plugins.set_hosted_enabled(&id, enabled) {
                    if !enabled {
                        self.end_keyboard_session_of(&id);
                    }
                    self.refresh_plugin_views();
                    return;
                }
                self.state.cfg.plugins.set(&id, enabled);
                if !enabled {
                    self.end_keyboard_session_of(&id);
                }
                if let Err(e) = self.dll_plugins.set_enabled(&id, enabled) {
                    log::error!("plugin {id}: {e:#}");
                }
                self.refresh_plugin_views();
                self.state.mark_dirty();
            }
            UiAction::BindingRecord(key) => self.input_bindings.start_recording(&key),
            UiAction::BindingCancel => self.input_bindings.recording = None,
            UiAction::BindingSet(key, text) => {
                if self.input_bindings.set_binding(&key, &text).is_ok() {
                    self.state.binding_drafts.remove(&key);
                }
            }
            UiAction::BindingUnbind(key) => {
                self.input_bindings.unbind(&key);
                self.state.binding_drafts.remove(&key);
            }
            UiAction::BindingReset(key) => {
                self.input_bindings.reset(&key);
                self.state.binding_drafts.remove(&key);
            }
            UiAction::SetPluginSetting(id, key, value) => {
                if !self.dll_plugins.owns(&id) {
                    return;
                }
                // Kept in the plugin's own file (plugin-settings/<id>.toml), not config.toml.
                if self.dll_plugins.set_setting_value(&id, &key, &value) {
                    if let Err(e) = self.dll_plugins.reload(&id) {
                        log::error!("plugin {id}: {e:#}");
                    }
                }
                self.refresh_plugin_views();
            }
            UiAction::CopyText(text) => {
                self.platform.clipboard_set(&text);
                let msg = if self.state.language == Language::Ja {
                    "クリップボードにコピーしました"
                } else {
                    "Copied to clipboard"
                };
                self.state.status(msg);
            }
            UiAction::ToggleKeyTarget => {
                self.state.keyboard.target = match self.state.keyboard.target {
                    KeyTarget::Desktop => KeyTarget::VrApp,
                    KeyTarget::VrApp => KeyTarget::Desktop,
                };
            }
            UiAction::KeyboardKey(hand) => {
                if self.state.cfg.keyboard.keypress_sound && self.vr_live() {
                    self.platform
                        .play_volume("keyboard_type", self.state.cfg.keyboard.sound_volume);
                }
                if self.state.cfg.keyboard.key_vibration {
                    if let Some(vr) = &mut self.vr {
                        vr.haptic(
                            hand,
                            0.02,
                            160.0,
                            self.state.cfg.input.vibration_strength * 0.5,
                        );
                    }
                }
            }
            UiAction::PcKey {
                scan,
                extended,
                mods,
                text,
            } => self.press_pc_key(scan, extended, mods, text),
            UiAction::SetLanguage(lang) => {
                self.state.set_language(lang);
                self.state.mark_dirty();
            }

            UiAction::ResetPerf => {
                self.state.perf_counters.reset();
                self.state.perf = self.state.perf_counters.snapshot(self.state.panels.len());
            }
            UiAction::ReplayTutorial => {
                self.state.tutorial = crate::state::TutorialState { active: true, ..Default::default() };
            }
            UiAction::SetMediaPlayPause => self.poll.media_command(MediaCommand::PlayPause),
            UiAction::SetMediaNext => self.poll.media_command(MediaCommand::Next),
            UiAction::SetMediaPrevious => self.poll.media_command(MediaCommand::Previous),
        }
    }

    /// Keys plugins sent. While the panels are hidden they go to the VR game (brought to
    /// the front first); otherwise to the window in front, as next did.
    fn send_plugin_keys(&mut self) {
        use crate::dllplugin::KeyRequest;
        let keys = self.dll_plugins.take_key_requests();
        if keys.is_empty() {
            return;
        }
        if !self.vr_live() {
            log::info!("dropped {} key request(s) from plugins: SteamVR is not connected", keys.len());
            return;
        }
        if crate::uac::is_active() {
            // A UAC prompt is up: only the user's own pointer and Asprena's
            // keyboard may answer it, never a plugin.
            log::info!("uac: dropped {} key request(s) from plugins while a UAC prompt is up", keys.len());
            return;
        }
        if !self.state.deck_visible {
            if let Some((pid, _)) = &self.scene {
                self.platform.focus_process(*pid);
            }
        }
        for k in keys {
            match k {
                KeyRequest::Text(t) => self.platform.send_text(&t),
                KeyRequest::Key { vk, down } => self.platform.send_key(vk, down),
                KeyRequest::Scan { scan, extended, down } => self.platform.send_scan_one(scan, extended, down),
            }
        }
    }

    /// The answer of an open picker.
    fn poll_pick(&mut self) {
        let Some(rx) = &self.picking else { return };
        let got = match rx.try_recv() {
            Ok(p) => p,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => None,
        };
        self.picking = None;
        let Some(path) = got else { return };
        log::info!("wallpaper: {path}");
        self.state.cfg.appearance.wallpaper = path;
        self.state.mark_dirty();
    }

    /// Notifications and sounds from DLL plugins, shown and played as the other plugins' are.
    /// Toasts from Windows (UserNotificationListener), when the setting is on.
    fn windows_notifications(&mut self) {
        let n = &self.state.cfg.notifications;
        let live = self.vr.is_some() && self.state.vr == VrStatus::Connected;
        let want = n.enabled && n.listen_desktop && live;
        if want && self.win_notes.is_none() {
            self.win_notes = Some(crate::winnotify::WinNotifications::start(true));
        }
        let Some(wn) = &self.win_notes else {
            self.state.platform.notification_access = crate::winnotify::Access::Unknown;
            return;
        };
        wn.set_enabled(want);
        self.state.platform.notification_access = wn.access();
        for w in wn.take() {
            let mut note = asprena_core::notifications::Notification::new(w.app_name, w.title, w.body);
            note.kind = NotificationKind::System;
            note.source = "windows".into();
            if let Some((rgba, size)) = w.icon {
                note.icon = Some(rgba.into());
                note.icon_size = size;
            }
            // Only where it came from: titles and bodies hold private text (senders,
            // subjects) and the log is pasted into bug reports.
            log::info!("notification from Windows: {}", note.app_name);
            self.state.notify(note);
        }
    }

    /// A plugin that keeps failing (panics it catches itself) is turned off for good.
    fn stop_failing_plugins(&mut self) {
        for (id, name) in self.dll_plugins.take_failing() {
            log::warn!("plugin {id} failed {} times; turned off", crate::dllplugin::crash::PANIC_LIMIT);
            let name = if name.trim().is_empty() { id.clone() } else { name };
            self.handle_action(UiAction::SetPluginEnabled(id, false));
            let (title, body) = if self.state.language == Language::Ja {
                ("プラグインを止めました".to_string(), format!("「{name}」がエラーを繰り返したので止めました。設定 ＞ プラグイン でオンに戻せます。"))
            } else {
                ("Plugin turned off".to_string(), format!("{name} kept failing, so it was turned off. Turn it on again in Settings > Plugins."))
            };
            self.state.toast(title, body, NotificationKind::Warning);
        }
    }

    fn plugin_notifications(&mut self) {
        use crate::dllplugin::abi::*;
        for n in self.dll_plugins.take_notifications() {
            let (dir, name) = self.dll_plugins.folder_of(&n.plugin).unwrap_or_default();
            // The sender the plugin names, else the plugin's own name.
            let name = if name.trim().is_empty() { n.plugin.clone() } else { name };
            let from = if n.app_name.trim().is_empty() { name } else { n.app_name.clone() };
            let mut note = asprena_core::notifications::Notification::new(from, n.title.clone(), n.body.clone());
            note.accent = n.accent;
            note.source = n.plugin.clone();
            if n.duration_s > 0.0 {
                note.ttl_sec = n.duration_s;
            }
            note.kind = match n.kind {
                ASP_NOTIFY_SUCCESS => NotificationKind::Success,
                ASP_NOTIFY_WARNING => NotificationKind::Warning,
                ASP_NOTIFY_ERROR => NotificationKind::Error,
                _ => NotificationKind::Plugin,
            };
            let icon = (!n.icon_file.is_empty()).then_some(n.icon_file.as_str());
            if let Some((rgba, size)) = self.plugin_icon(&n.plugin, icon) {
                note.icon = Some(rgba.into());
                note.icon_size = size;
            }
            if !n.sound_file.is_empty() {
                match resolve_sound(Some(&dir), &n.sound_file) {
                    Some(path) => {
                        note.own_sound = true;
                        if self.state.cfg.notifications.sound && self.state.cfg.notifications.enabled && self.vr_live() {
                            self.sound.play(path, n.sound_volume);
                        }
                    }
                    None => log::warn!("plugin {}: sound not found: {}", n.plugin, n.sound_file),
                }
            }
            let own_sound = note.own_sound;
            // Only where it came from (see windows_notifications).
            log::info!("notification from plugin {}", n.plugin);
            self.state.notify(note);
            if own_sound {
                // Its own sound already played; skip the default one.
                self.last_unread = self.state.journal.unread;
            }
        }
        let sounds = self.dll_plugins.take_sounds();
        if !self.vr_live() {
            return;
        }
        for s in sounds {
            match s.name.as_str() {
                // The plugin's volume × that effect's own volume setting.
                "" | "notification" => self.platform.play_volume(
                    "notification",
                    s.volume * self.state.cfg.effect_volume("notification"),
                ),
                "key_press" => self.platform.play_volume(
                    "keyboard_type",
                    s.volume * self.state.cfg.effect_volume("key_press"),
                ),
                file => {
                    let dir = self.dll_plugins.folder_of(&s.plugin).map(|f| f.0);
                    if let Some(p) = resolve_sound(dir.as_deref(), file) {
                        // Scaled by the notification volume, as the other plugins' sound files.
                        self.sound.play(p, s.volume * self.state.cfg.effect_volume(file));
                    }
                }
            }
        }
    }

    /// Panels plugins opened or closed, and their hide/show requests.
    fn apply_plugin_panels(&mut self) {
        if self.dll_plugins.take_toggle_request() {
            self.toggle_deck();
        }
        for r in self.dll_plugins.take_panel_requests() {
            match r {
                crate::dllplugin::PanelRequest::Open { name, owner, source, pose, width_m } => {
                    // A name already in use: the same plugin re-opening
                    // updates its panel; anyone else's panel (the user's,
                    // another plugin's, the UAC prompt's) is not taken
                    // over or shadowed by a duplicate id.
                    let existing = self.state.cfg.panels.iter().position(|p| p.id == name);
                    let same_owner = self.plugin_panel_owners.get(&name) == Some(&owner);
                    if existing.is_some() && !same_owner {
                        log::warn!("plugin panel {name}: name already in use, refused");
                        self.dll_plugins.panel_rejected(&name, &owner);
                        continue;
                    }
                    if existing.is_none() && self.state.cfg.panels.len() >= MAX_PANELS {
                        log::warn!("plugin panel {name}: at most {} panels", MAX_PANELS);
                        self.dll_plugins.panel_rejected(&name, &owner);
                        continue;
                    }
                    let mut panel = PanelConfig::default();
                    panel.title = source.short_label();
                    panel.source = source;
                    panel.id = name.clone();
                    self.state.cfg.new_panel.apply(&mut panel);
                    panel.width_m = width_m;
                    let anchor = self.deck.anchor.unwrap_or_else(|| asprena_core::math::level_pose(&self.hmd()));
                    panel.local_pose = Some(pose_to_array(&pose_inverse(&anchor).composed(&pose)));
                    panel.pinned = false;
                    // For this run only.
                    panel.temporary = true;
                    match existing {
                        Some(i) => self.state.cfg.panels[i] = panel,
                        None => self.state.cfg.panels.push(panel),
                    }
                    self.plugin_panel_owners.insert(name, owner);
                    self.state.sync_panels();
                }
                crate::dllplugin::PanelRequest::Close { name } => {
                    if self.state.cfg.panels.iter().any(|p| p.id == name) {
                        self.handle_action(UiAction::RemovePanel(name));
                    }
                }
                crate::dllplugin::PanelRequest::Crop { name, crop: [left, top, right, bottom] } => {
                    if let Some(p) = self.state.cfg.panels.iter_mut().find(|p| p.id == name) {
                        p.crop = asprena_core::config::CropRect { left, top, right, bottom };
                        self.state.sync_panels();
                    }
                }
                crate::dllplugin::PanelRequest::Lock { name, locked } => {
                    if let Some(p) = self.state.cfg.panels.iter_mut().find(|p| p.id == name) {
                        p.locked = locked;
                    }
                }
            }
        }
    }

    /// Shows a UAC prompt in VR: on a visible panel of its monitor, or on a
    /// panel added in front of the user for as long as the prompt is up.
    fn apply_uac(&mut self) {
        // Only with SteamVR connected: without it nobody sees the UAC panel.
        let live = self.vr_live();
        self.uac.set_cursor(self.state.cfg.capture.capture_cursor == asprena_core::config::CaptureCursor::Embedded);
        let mut events = self.uac.set_wanted(self.state.cfg.general.run_as_admin && live);
        events.extend(self.uac.tick());
        for ev in events {
            match ev {
                crate::uac::UacEvent::Shown(rect) => {
                    if self.uac_panel.is_none() {
                        self.deck.cursor_hold = Some(None);
                    }
                    let Some((index, device)) = crate::capture::monitor_at_rect(rect) else {
                        log::warn!("uac: no monitor at {rect:?}");
                        continue;
                    };
                    if let Some(id) = &self.uac_panel {
                        // The prompt moved to another monitor.
                        if let Some(p) = self.state.cfg.panels.iter_mut().find(|p| &p.id == id) {
                            p.source = CaptureSource::Monitor { index, device };
                            self.state.sync_panels();
                        }
                        continue;
                    }
                    let deck_visible = self.state.deck_visible;
                    let shown = self.state.cfg.panels.iter().any(|p| {
                        p.visible
                            && (deck_visible || p.pinned)
                            && p.source.matches_monitor(index, &device)
                    });
                    if !shown {
                        self.add_uac_panel(CaptureSource::Monitor { index, device });
                    }
                }
                crate::uac::UacEvent::Hidden => {
                    self.deck.cursor_hold = None;
                    if let Some(id) = self.uac_panel.take() {
                        self.handle_action(UiAction::RemovePanel(id));
                    }
                }
            }
        }
    }

    fn add_uac_panel(&mut self, source: CaptureSource) {
        let mut panel = PanelConfig::default();
        panel.title = "UAC".into();
        panel.source = source;
        // Not over a user's panel that happens to carry this id: removing
        // the prompt panel must not take theirs with it.
        panel.id = "uac-prompt".into();
        let mut n = 2;
        while self.state.cfg.panels.iter().any(|p| p.id == panel.id) {
            panel.id = format!("uac-prompt-{n}");
            n += 1;
        }
        self.state.cfg.new_panel.apply(&mut panel);
        let hmd = self.hmd();
        let flat = asprena_core::math::level_pose(&hmd);
        let pos = flat.transform_point(Vec3::new(0.0, -0.05, -panel.distance_m));
        let world = Pose::new(pos, asprena_core::math::facing_rotation(hmd.position, pos));
        let anchor = self.deck.anchor.unwrap_or(flat);
        panel.local_pose = Some(pose_to_array(&pose_inverse(&anchor).composed(&world)));
        // Shown even with the deck hidden, never saved, gone with the prompt.
        panel.pinned = true;
        panel.temporary = true;
        self.uac_panel = Some(panel.id.clone());
        self.state.cfg.panels.push(panel);
        self.state.sync_panels();
    }

    fn add_panel(&mut self, source: CaptureSource) {
        let max = MAX_PANELS;
        if self.state.cfg.panels.len() >= max {
            let msg = if self.state.language == Language::Ja {
                format!("パネルは {max} 枚までです")
            } else {
                format!("At most {max} panels")
            };
            self.state.status(msg);
            return;
        }
        let mut panel = PanelConfig::default();
        panel.source = source.clone();
        panel.title = source.short_label();
        // The count and the clock can both repeat (delete, re-add in the
        // same millisecond); the run-wide counter cannot, and the loop
        // keeps clear of a hand-edited id that already looks like this.
        loop {
            panel.id = format!(
                "panel-{}-{}-{}",
                self.state.cfg.panels.len(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0),
                self.next_panel_seq
            );
            self.next_panel_seq += 1;
            if self.state.cfg.panels.iter().all(|p| p.id != panel.id) {
                break;
            }
        }
        self.state.cfg.new_panel.apply(&mut panel);
        // New panels appear where the user is looking, a little apart from
        // each other, and then stay there in the room.
        let n = self.state.cfg.panels.len() as f32;
        let hmd = self.hmd();
        let flat = asprena_core::math::level_pose(&hmd);
        let pos = flat.transform_point(Vec3::new(0.12 * (n % 3.0 - 1.0), -0.05, -panel.distance_m));
        let world = Pose::new(pos, asprena_core::math::facing_rotation(hmd.position, pos));
        let anchor = self
            .deck
            .anchor
            .unwrap_or_else(|| asprena_core::math::level_pose(&hmd));
        panel.local_pose = Some(pose_to_array(&pose_inverse(&anchor).composed(&world)));
        panel.pinned = false;
        let msg = self
            .state
            .t("wrist_menu.panel_added")
            .replace("{name}", &panel.title);
        self.state.status(msg);
        self.state.cfg.panels.push(panel);
        self.state.selected_panel = self.state.cfg.panels.last().map(|p| p.id.clone());
        self.state.mark_dirty();
    }

    fn save_config(&mut self) {
        if let Some(vr) = self.vr.as_mut().filter(|_| !isolated()) {
            let want = self.state.cfg.general.start_with_steamvr;
            if self.applied_auto_launch != Some(want) {
                vr.set_auto_launch("dev.asprena.overlay", want);
                self.applied_auto_launch = Some(want);
            }
        }
        if !isolated() {
            let want = crate::update::wanted_at_sign_in(&self.state.cfg.general);
            if self.applied_sign_in_check != Some(want) {
                self.platform.set_sign_in_check(want);
                self.applied_sign_in_check = Some(want);
            }
        }
        let profile_name = self.state.cfg.active_profile.clone();
        self.state
            .cfg
            .profiles
            .insert(profile_name, ProfileSnapshot::capture(&self.state.cfg));
        self.config_store.config = self.state.cfg.clone();
        if let Err(e) = self.config_store.save() {
            log::error!("save config: {e}");
            self.state.status(format!("Could not save config: {e}"));
        }
    }

    /// Turns updating on (main.rs; not for the test runs): the first look is a
    /// minute from now. Says so when the last update failed.
    pub fn enable_updates(&mut self) {
        use crate::state::UpdateUi;
        if !crate::update::enabled() {
            return;
        }
        self.state.update = UpdateUi::Idle;
        self.update_next = Some(Instant::now() + Duration::from_secs(60));
        if let Some((version, why)) = crate::update::failed(&crate::update::folder(&self.state.paths)) {
            log::warn!("the update to {version} failed: {why}");
            self.state.update = UpdateUi::Failed(why);
        }
    }

    /// The look at sign-in downloaded an update (update.rs) and started this copy to offer it.
    pub fn start_for_update(&mut self) {
        if let Some(version) = crate::update::downloaded(&crate::update::folder(&self.state.paths)) {
            self.state.update = crate::state::UpdateUi::Ready(version);
            (self.offer_update, self.only_for_update) = (true, true);
        }
    }

    /// Looks for the newest version of the channel, and does with it what `aim` says.
    fn look_for_update(&mut self, aim: UpdateAim) {
        use crate::state::UpdateUi;
        if self.update_look.is_some() || self.update_job.is_some() || (isolated() && !crate::update::enabled()) {
            return;
        }
        let channel = crate::update::channel(&self.state.cfg.general);
        let folder = crate::update::folder(&self.state.paths);
        let next = if aim == UpdateAim::Install { UpdateUi::Getting } else { UpdateUi::Looking };
        let before = std::mem::replace(&mut self.state.update, next);
        let job = std::thread::spawn(move || crate::update::look(channel, &folder, aim != UpdateAim::Tell));
        self.update_look = Some(UpdateLook { job, aim, before });
    }

    fn poll_update(&mut self, now: Instant) {
        use crate::state::UpdateUi;
        use asprena_core::update::Mode;
        if self.update_next.is_some_and(|t| now >= t) {
            self.update_next = Some(now + Duration::from_secs(24 * 3600));
            // Also with one waiting: a newer one replaces it. One chosen in VR is looked for
            // again anyway, once SteamVR ends.
            if self.state.cfg.general.auto_update != Mode::Off && !matches!(self.state.update, UpdateUi::AfterVr(_)) {
                self.look_for_update(self.update_aim());
            }
        }
        // Found while SteamVR ran: downloaded once it has ended.
        if matches!(self.state.update, UpdateUi::Found(_)) && self.update_aim() == UpdateAim::Download {
            self.look_for_update(UpdateAim::Download);
        }
        if let Some(UpdateLook { job, aim, before }) = self.update_look.take_if(|l| l.job.is_finished()) {
            self.desktop_dirty = true;
            self.state.update = match job.join() {
                Ok(Ok(Some(version))) => {
                    let had = matches!(&before, UpdateUi::Ready(v) | UpdateUi::AfterVr(v) if *v == version);
                    let ready = had || aim != UpdateAim::Tell;
                    let news = if ready { !had } else { before != UpdateUi::Found(version.clone()) };
                    if news && aim != UpdateAim::Install && crate::update::enabled() {
                        log::info!("update: {} is out (downloaded: {ready})", version);
                        // The settings say so (ui/install.rs); a notification only where that was chosen.
                        if self.state.cfg.general.auto_update == Mode::Notify {
                            let words = if ready { "update.ready" } else { "update.found" };
                            let line = self.state.t(words).replace("{}", &version);
                            self.state.toast(self.state.t("update.title"), line, asprena_core::notifications::NotificationKind::Info);
                        }
                        let general = &self.state.cfg.general;
                        if ready {
                            self.offer_update = !crate::update::by_itself(general, crate::elevation::is_elevated());
                        } else if self.vr.is_none() {
                            if let Err(e) = crate::update::tell(general, &version) {
                                log::warn!("update: no Windows notification: {e:#}");
                            }
                        }
                    }
                    if ready { UpdateUi::Ready(version) } else { UpdateUi::Found(version) }
                }
                Ok(Ok(None)) => UpdateUi::Latest,
                Ok(Err(e)) => {
                    log::warn!("looking for an update: {e:#}");
                    // What was known before still holds, also for Update. Not a download that
                    // failed: it would be tried again at once.
                    let (version, kept) = match before {
                        UpdateUi::Ready(v) | UpdateUi::AfterVr(v) => (v.clone(), UpdateUi::Ready(v)),
                        UpdateUi::Found(v) if aim == UpdateAim::Tell => (v.clone(), UpdateUi::Found(v)),
                        _ => (String::new(), UpdateUi::Failed(format!("{e:#}"))),
                    };
                    if !version.is_empty() {
                        let line = self.state.t("update.kept").replace("{}", &version);
                        self.state.toast(self.state.t("update.title"), line, asprena_core::notifications::NotificationKind::Warning);
                    }
                    kept
                }
                Err(_) => UpdateUi::Failed("the update thread failed".into()),
            };
            if aim == UpdateAim::Install {
                self.install_update();
            }
        }
        if self.offer_update && self.vr.is_none() {
            self.offer_update = false;
            self.state.settings_tab = crate::state::SettingsTab::About;
            self.state.changelog_open = false;
            self.platform.show();
            self.desktop_dirty = true;
        }
        // Still here once the updater has ended: it stopped before closing this copy.
        if let Some(job) = self.update_job.take_if(|j| j.is_finished()) {
            let why = match job.join() {
                Ok(Ok(_)) => crate::update::failed(&crate::update::folder(&self.state.paths)).map(|(_, why)| why),
                Ok(Err(e)) => Some(format!("{e:#}")),
                Err(_) => None,
            };
            let why = why.unwrap_or_else(|| "the updater stopped".into());
            log::warn!("update: {why}");
            self.state.toast(self.state.t("update.title"), self.state.t("update.failed").replace("{}", &why), asprena_core::notifications::NotificationKind::Warning);
            self.state.update = UpdateUi::Failed(why);
        }
        // Chosen in VR: once SteamVR has ended, look again so the newest goes in.
        if matches!(self.state.update, UpdateUi::AfterVr(_)) && self.vr.is_none() {
            self.look_for_update(UpdateAim::Install);
        }
    }

    /// What a look does that nobody asked to update: no download while SteamVR runs, as it would
    /// compete with a game, and none that could not be put in.
    fn update_aim(&self) -> UpdateAim {
        if self.state.cfg.general.auto_update.downloads() && self.vr.is_none() && crate::update::enabled() { UpdateAim::Download } else { UpdateAim::Tell }
    }

    fn install_update(&mut self) {
        use crate::state::UpdateUi;
        let (UpdateUi::Ready(version) | UpdateUi::AfterVr(version)) = self.state.update.clone() else { return };
        if self.vr.is_some() && crate::update::needs_uac() {
            self.state.update = UpdateUi::AfterVr(version);
            return;
        }
        self.save_config();
        match crate::update::start(&crate::update::folder(&self.state.paths), true, self.platform.is_visible()) {
            Ok(job) => {
                self.update_job = Some(job);
                self.state.update = UpdateUi::Installing;
            }
            Err(e) => self.state.update = UpdateUi::Failed(format!("{e:#}")),
        }
    }

    /// Asprena is ending: whether an update goes in now. Chosen in VR, or by
    /// itself (`update::by_itself`); one that
    /// failed before is not tried again by itself. What goes in is the newest that was downloaded; a look still going is not
    /// waited for.
    pub fn update_at_exit(&self) -> Option<std::path::PathBuf> {
        use crate::state::UpdateUi;
        let folder = crate::update::folder(&self.state.paths);
        let look = self.update_look.as_ref();
        let wanted = match look.map_or(&self.state.update, |l| &l.before) {
            UpdateUi::AfterVr(_) => true,
            UpdateUi::Ready(_) if look.is_some_and(|l| l.aim == UpdateAim::Install) => true,
            UpdateUi::Ready(version) => {
                crate::update::by_itself(&self.state.cfg.general, crate::elevation::is_elevated())
                    && crate::update::failed(&folder).is_none_or(|(v, _)| v != *version)
            }
            _ => false,
        };
        (wanted && !crate::platform::session_ending()).then_some(folder)
    }

    /// Asprena is ending: whether a version found while SteamVR ran is still to be downloaded.
    pub fn update_after_vr(&self) -> bool {
        let known = self.update_look.as_ref().map_or(&self.state.update, |l| &l.before);
        matches!(known, crate::state::UpdateUi::Found(_))
            && self.state.cfg.general.auto_update.downloads()
            && crate::update::enabled()
            && !crate::platform::session_ending()
    }

    /// Installs this copy (install.rs): UAC is asked on a thread of its own,
    /// so the window and VR keep drawing meanwhile.
    fn start_install(&mut self, admin: bool) {
        if self.install_job.is_some() || isolated() {
            return;
        }
        self.state.install.error = None;
        match crate::install::request(admin) {
            Ok(job) => {
                self.install_job = Some((job, admin));
                self.state.install.busy = true;
            }
            Err(e) => self.state.install.error = Some(format!("{e:#}")),
        }
    }

    /// Once the installer has finished: the install screen says so, and waits
    /// for the user to restart into the installed copy.
    fn poll_install(&mut self) {
        if !self.install_job.as_ref().is_some_and(|(job, _)| job.is_finished()) {
            return;
        }
        let Some((job, admin)) = self.install_job.take() else { return };
        self.state.install.busy = false;
        let result = match job.join() {
            Ok(Ok(0)) => Ok(()),
            Ok(Ok(code)) => Err(match asprena_core::install::Fail::from_code(code) {
                Some(why) => anyhow::anyhow!("{}", self.state.t(why.key())),
                None => anyhow::anyhow!("the installer stopped (exit code {code})"),
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(anyhow::anyhow!("the installer thread failed")),
        };
        let installed = result.and_then(|()| {
            crate::install::installed().ok_or_else(|| anyhow::anyhow!("the installed copy was not found"))
        });
        let installed = match installed {
            Ok(i) => i,
            Err(e) => {
                log::warn!("install: {e:#}");
                self.state.install.error = Some(format!("{e:#}"));
                return;
            }
        };
        log::info!("installed to {}", installed.dir.display());
        if admin {
            // The task now names the installed exe (the installer registered it).
            self.state.cfg.general.run_as_admin = true;
        }
        // The installed copy, which starts next, reads the same settings.
        for (id, _, on) in &self.state.install.plugins {
            self.state.cfg.plugins.set(id, *on);
        }
        self.save_config();
        self.state.install.done = true;
    }

    /// Starts the installed copy (it waits for this one to exit) and exits.
    fn restart_installed(&mut self) {
        let started = crate::install::installed()
            .ok_or_else(|| anyhow::anyhow!("the installed copy was not found"))
            .and_then(|i| crate::install::hand_off(&i, &[]));
        if let Err(e) = started {
            self.state.install.error = Some(format!("{}: {e:#}", self.state.t("install.restart_failed")));
            return;
        }
        self.running = false;
    }

    /// Admin mode on/off, with the UAC helper that belongs to it. Asks UAC once
    /// (unless already elevated); turning it on restarts Asprena elevated.
    fn set_run_as_admin(&mut self, on: bool) {
        use crate::elevation;
        // Admin mode starts only an installed copy: turning it on here opens
        // the install screen (with "turn on admin mode too").
        if on && !self.state.install.admin_allowed {
            self.handle_action(UiAction::OpenInstall);
            return;
        }
        let arg = if on { elevation::INSTALL_ARG } else { elevation::REMOVE_ARG };
        let result = if !on && !elevation::task_present() && !crate::uac_setup::present() {
            // Nothing to remove: nothing to ask UAC for.
            Ok(())
        } else if elevation::is_elevated() {
            if on {
                elevation::turn_on()
            } else {
                elevation::turn_off()
            }
        } else {
            match elevation::run_elevated_and_wait(arg) {
                Ok(0) => Ok(()),
                Ok(code) => Err(anyhow::anyhow!("exit code {code}")),
                Err(e) => Err(e),
            }
        };
        if let Err(e) = &result {
            log::warn!("admin mode {}: {e:#}", if on { "on" } else { "off" });
            // UAC was refused or it failed: the task is as it was, so the setting too.
            self.state.status(format!("Admin mode was not turned {}: {e}", if on { "on" } else { "off" }));
            return;
        }
        self.state.cfg.general.run_as_admin = on;
        self.save_config();
        if on && elevation::is_elevated() {
            self.state.install.uac_helper = crate::uac_setup::state();
            if self.state.install.uac_helper != asprena_core::uac::Installed::Ready {
                self.state.status("The UAC helper could not be installed (see the log)");
            }
            self.uac.helper_changed();
        }
        if on && !elevation::is_elevated() && elevation::started_by_task() {
            // The task still counts as running until this copy ends, so it would
            // not start another one now.
            self.state.status("Admin mode is set up again; restart Asprena to use it");
        } else if on && !elevation::is_elevated() {
            // A restart from the open window: the elevated copy opens its window too.
            let _ = std::fs::remove_file(self.config_store.paths.config_dir.join(asprena_core::startup::NO_WINDOW_MARK));
            match elevation::start_task() {
                Ok(()) => {
                    log::info!("admin mode on: restarting elevated");
                    self.running = false;
                }
                Err(e) => self
                    .state
                    .status(format!("Admin mode is on; restart Asprena to use it ({e})")),
            }
        } else if !on {
            self.state
                .status("Admin mode is off; it takes effect at the next start");
        }
    }

    fn autosave(&mut self) {
        if self.state.dirty && self.dirty_save.elapsed() > Duration::from_millis(1200) {
            self.save_config();
            self.state.dirty = false;
            self.dirty_save = Instant::now();
        }
    }

    // ---- Window event plumbing -------------------------------------------------

    fn desktop_surface_event(&mut self, event: Event) {
        let size = self.platform.client_size();
        if !self.surfaces.contains_key(&SurfaceId::Desktop) {
            let new = self.own_ui.surface(desktop_screen(), size);
            self.surfaces.extend(new.map(|s| (SurfaceId::Desktop, s)));
        }
        if let Some(s) = self.surfaces.get_mut(&SurfaceId::Desktop) {
            s.push(event);
        }
        self.desktop_dirty = true;
    }

    pub fn on_mouse_move(&mut self, x: i32, y: i32) {
        self.last_mouse = xy(x as f32, y as f32);
        self.desktop_surface_event(Event::PointerMoved(Pointing::MOUSE, self.last_mouse));
    }

    pub fn on_mouse_button(&mut self, button: u8, down: bool) {
        let button = match button {
            1 => Button::Secondary,
            2 => Button::Middle,
            _ => Button::Primary,
        };
        self.desktop_surface_event(Event::PointerButton {
            hand: Pointing::MOUSE,
            pos: self.last_mouse,
            button,
            pressed: down,
        });
    }

    pub fn on_scroll(&mut self, delta: f32) {
        self.desktop_surface_event(Event::Notch(xy(0.0, delta * 60.0)));
    }

    pub fn on_key(&mut self, vk: u16, down: bool) {
        let key = vk_to_key(vk);
        if let Some(key) = key {
            self.desktop_surface_event(Event::Key { key, pressed: down, modifiers: Modifiers::default() });
        }
    }

    pub fn on_char(&mut self, c: char) {
        if !c.is_control() {
            self.desktop_surface_event(Event::Text(c.to_string()));
        }
    }

    pub fn on_resize(&mut self, w: u32, h: u32) {
        self.platform.resize(w, h);
        let _ = self.renderer.resize(w, h);
        self.desktop_dirty = true;
    }

    pub fn on_paint(&mut self) {}

    /// The desktop window was minimized: with "minimize to tray" it leaves
    /// the taskbar and stays in the tray.
    pub fn on_minimize(&mut self) {
        if self.state.cfg.general.minimize_to_tray {
            self.platform.hide();
        }
    }

    pub fn on_close(&mut self) {
        if self.state.cfg.general.close_to_tray && !(self.only_for_update && self.vr.is_none()) {
            self.platform.hide();
        } else {
            self.running = false;
        }
    }

    /// The tray menu (platform/win32.rs): 100 "Open Asprena" and a double
    /// click, 101 what another copy of Asprena posts to open the window,
    /// 107 "Quit". Both open only the window: it is the settings screen,
    /// and in VR the wrist menu opens settings there.
    pub fn on_tray_command(&mut self, id: usize) {
        match id {
            100 | 101 => {
                self.platform.show();
                self.desktop_dirty = true;
            }
            107 => self.running = false,
            _ => {}
        }
    }

    /// The tray menu's two items, in the UI language: "Open Asprena", "Quit".
    pub fn tray_menu_labels(&self) -> [&'static str; 2] {
        [tr(self.state.language, "tray.open"), tr(self.state.language, "app.quit")]
    }

    /// The tray icon's tooltip, in the UI language: "Asprena — VR connected · 3 panels".
    fn tray_tooltip(&self) -> String {
        let lang = self.state.language;
        let vr = match self.state.vr {
            VrStatus::Connected => "tray.vr_connected",
            VrStatus::Waiting => "app.steamvr_wait",
            VrStatus::Mock | VrStatus::Disabled => "app.mock_mode",
            VrStatus::Error => "tray.vr_lost",
        };
        let panels = tr(lang, "tray.panels").replace("{}", &self.state.panels.len().to_string());
        format!("Asprena — {} · {}", tr(lang, vr), panels)
    }
}

impl App {
    /// The surface that should receive typed keys, if an Asprena text
    /// field (e.g. a settings field) has focus.
    fn focused_surface(&mut self) -> Option<&mut Surface> {
        let id = self.deck.focused?;
        if id == SurfaceId::Keyboard {
            return None;
        }
        self.surfaces.get_mut(&id)
    }

    fn press_pc_key(
        &mut self,
        scan: u16,
        extended: bool,
        mods: asprena_core::pc_keyboard::PcModifiers,
        text: Option<char>,
    ) {
        use asprena_core::keyboard::KeyCode;
        if self.focused_surface().is_some() {
            // An Asprena text field has focus: type into it directly.
            let code = match (scan, extended) {
                (0x0E, _) => Some(KeyCode::Backspace),
                (0x1C, _) => Some(KeyCode::Enter),
                (0x0F, _) => Some(KeyCode::Tab),
                (0x01, _) => Some(KeyCode::Escape),
                (0x53, true) => Some(KeyCode::Delete),
                (0x4B, true) => Some(KeyCode::Left),
                (0x4D, true) => Some(KeyCode::Right),
                (0x48, true) => Some(KeyCode::Up),
                (0x50, true) => Some(KeyCode::Down),
                _ => None,
            };
            if let Some(code) = code {
                self.press_key(code, mods.ctrl);
            } else if let Some(c) = text {
                if mods.ctrl {
                    self.press_ctrl_char(c.to_ascii_lowercase());
                } else {
                    self.type_text(&c.to_string());
                }
            }
            return;
        }
        self.aim_keys();
        // Those a click holds are down already, and must not come up with this key.
        let held = self.deck.desktop_button.map_or_else(Default::default, |(_, mods)| mods);
        self.platform.send_scan(scan, extended, &mods.without(held).scans());
    }

    fn type_text(&mut self, text: &str) {
        if let Some(s) = self.focused_surface() {
            s.push(Event::Text(text.to_string()));
            self.deck.force_render = true;
            return;
        }
        self.aim_keys();
        self.platform.send_text(text);
    }

    fn press_key(&mut self, code: asprena_core::keyboard::KeyCode, ctrl: bool) {
        let Some(vk) = keycode_to_vk(code) else {
            return;
        };
        if let Some(s) = self.focused_surface() {
            if let Some(key) = vk_to_key(vk) {
                let modifiers = Modifiers { ctrl, ..Default::default() };
                for pressed in [true, false] {
                    s.push(Event::Key { key, pressed, modifiers });
                }
                self.deck.force_render = true;
            }
            return;
        }
        self.aim_keys();
        self.platform.send_combo(ctrl, vk);
    }

    fn press_ctrl_char(&mut self, c: char) {
        let vk = c.to_ascii_uppercase() as u16;
        if let Some(s) = self.focused_surface() {
            match c {
                'c' => s.push(Event::Copy),
                'x' => s.push(Event::Cut),
                'v' => {
                    if let Some(t) = self.platform.clipboard_get() {
                        if let Some(s) = self.focused_surface() {
                            s.push(Event::Paste(t));
                        }
                    }
                }
                _ => {
                    if let Some(key) = vk_to_key(vk) {
                        for pressed in [true, false] {
                            s.push(Event::Key { key, pressed, modifiers: Modifiers { ctrl: true, ..Default::default() } });
                        }
                    }
                }
            }
            self.deck.force_render = true;
            return;
        }
        if c.is_ascii_alphanumeric() {
            self.aim_keys();
            self.platform.send_combo(true, vk);
        }
    }

    /// A plugin asks for the draft keyboard (older plugins' `set_keyboard_draft`).
    /// The first plugin owns it; repeating the request (about once a second)
    /// keeps it alive, otherwise it ends after 3 s. With `pinned` it stays
    /// visible while the deck is hidden. The keyboard's previous state comes
    /// back afterwards.
    /// DLL plugins showing or putting away the keyboard (keyboard_show): pinned, its keys
    /// going to the VR game (brought to the front first), as for a text field in the game.
    fn plugin_keyboard(&mut self) {
        for (owner, show) in self.dll_plugins.take_keyboard_requests() {
            if !show {
                if self.deck.kb_session.as_ref().is_some_and(|s| s.owner == owner) {
                    log::info!("keyboard put away by plugin {owner}");
                    self.end_keyboard_session();
                }
                continue;
            }
            match &self.deck.kb_session {
                Some(s) if s.owner != owner => continue,
                Some(_) => {}
                None => {
                    log::info!("keyboard shown by plugin {owner}");
                    self.deck.kb_session = Some(crate::deck::KbSession {
                        prev_open: self.state.keyboard_open,
                        prev_target: self.state.keyboard.target,
                        owner: owner.clone(),
                    });
                }
            }
            // Direct write, not set_keyboard_open: a plugin session
            // is temporary and prev_open is what gets restored, so
            // the remembered hidden state must not learn about it,
            // or showing the deck would reopen a keyboard the
            // session already closed.
            self.state.keyboard_open = true;
            self.state.keyboard.target = KeyTarget::VrApp;
            self.deck.force_render = true;
        }
    }

    fn end_keyboard_session_of(&mut self, owner: &str) {
        if self.deck.kb_session.as_ref().map(|s| s.owner == owner).unwrap_or(false) {
            self.end_keyboard_session();
        }
    }

    /// Notification icon: `icon_file` from the command, else the plugin's
    /// icon.png. Decoded to 64×64 RGBA.
    fn plugin_icon(&mut self, id: &str, icon_file: Option<&str>) -> Option<(Vec<u8>, (u32, u32))> {
        let dir = self.dll_plugins.folder_of(id).map(|f| f.0)?;
        let path = match icon_file.filter(|f| !f.is_empty()) {
            // Only inside the plugin's folder (host_notify checks too).
            Some(f) if crate::dllplugin::inside_folder(f) => dir.join(f),
            Some(f) => {
                log::warn!("plugin {id}: icon outside its folder refused: {f}");
                return None;
            }
            None => dir.join("icon.png"),
        };
        if !path.is_file() {
            if icon_file.is_some() {
                log::warn!("plugin {id}: icon not found: {}", path.display());
            }
            return None;
        }
        let key = path.to_string_lossy().to_string();
        if let Some(hit) = self.icon_cache.get(&key) {
            return hit.clone();
        }
        // A huge picture would take a lot of memory to decode: refuse it first
        // (the size is checked before any pixels are decoded).
        const ICON_FILE_MAX: u64 = 8 << 20;
        const ICON_SIDE_MAX: u32 = 4096;
        let decoded = if std::fs::metadata(&path).is_ok_and(|m| m.len() <= ICON_FILE_MAX) {
            let limits = crate::imaging::Limits { max_side: ICON_SIDE_MAX, max_bytes: u64::MAX };
            crate::imaging::decode_file(&path, limits, crate::imaging::Fit::Within(64, 64))
                .map(|img| (img.rgba, (img.width, img.height)))
                .ok()
        } else {
            None
        };
        if decoded.is_none() {
            log::warn!("plugin {id}: icon too large or unreadable: {}", path.display());
        }
        self.icon_cache.insert(key, decoded.clone());
        decoded
    }

    fn end_keyboard_session(&mut self) {
        // Only a session that actually ran restores the previous state:
        // without one (a plugin reload, say) the user's own keyboard
        // target must stay as they set it.
        if let Some(s) = self.deck.kb_session.take() {
            self.state.keyboard_open = s.prev_open;
            self.state.keyboard.target = target_after_session(Some(&s), self.default_key_target());
            if !self.state.keyboard_open {
                self.clear_keyboard_held();
            }
        }
    }

    /// The keyboard closed: one-shot modifiers, the double-tap timer and
    /// held/repeating keys do not carry into the next opening (locked
    /// modifiers stay, as they are a setting-like state).
    fn clear_keyboard_held(&mut self) {
        let kb = &mut self.state.keyboard;
        kb.pc_mods = kb.pc_locked;
        kb.pc_mod_tap = None;
        kb.pc_held = [None, None];
        kb.pc_repeat = None;
    }
}

/// Where the keyboard types once a plugin's session ends: where it typed before when it
/// was open before (the user's choice stays), else as for a newly opened keyboard.
fn target_after_session(s: Option<&crate::deck::KbSession>, default: KeyTarget) -> KeyTarget {
    match s {
        Some(s) if s.prev_open => s.prev_target,
        _ => default,
    }
}

fn manifest_path(assets: &std::path::Path, rel: &str) -> Option<PathBuf> {
    let p = assets.join(rel);
    if p.exists() {
        Some(p)
    } else {
        None
    }
}

fn keycode_to_vk(code: asprena_core::keyboard::KeyCode) -> Option<u16> {
    use asprena_core::keyboard::KeyCode::*;
    Some(match code {
        Backspace => 0x08,
        Tab => 0x09,
        Enter => 0x0d,
        Escape => 0x1b,
        Space => 0x20,
        Left => 0x25,
        Up => 0x26,
        Right => 0x27,
        Down => 0x28,
        Delete => 0x2e,
        Home => 0x24,
        End => 0x23,
        PageUp => 0x21,
        PageDown => 0x22,
        Insert => 0x2d,
        Shift => 0x10,
        Ctrl => 0x11,
        Alt => 0x12,
        _ => return None,
    })
}

fn vk_to_key(vk: u16) -> Option<Key> {
    Some(match vk {
        0x08 => Key::Backspace,
        0x09 => Key::Tab,
        0x0d => Key::Enter,
        0x1b => Key::Escape,
        0x20 => Key::Space,
        0x25 => Key::Left,
        0x26 => Key::Up,
        0x27 => Key::Right,
        0x28 => Key::Down,
        0x2e => Key::Delete,
        0x24 => Key::Home,
        0x23 => Key::End,
        0x21 => Key::PageUp,
        0x22 => Key::PageDown,
        0x41..=0x5a => Key::Letter(char::from(vk as u8)),
        _ => return None,
    })
}

fn os_version() -> String {
    format!("Windows ({})", std::env::consts::ARCH)
}

/// Carries a freshly connected OpenVR session from the connect thread to the
/// UI thread. OpenVR's function tables are not tied to the thread that called
/// VR_Init, and the session is only used by one thread at a time.
struct SendVr(OpenVr);
unsafe impl Send for SendVr {}

/// Set by the tests that run a copy of the app beside the user's own
/// (`ASPRENA_ISOLATED`): nothing outside its own folder is registered or changed
/// (SteamVR's manifest and auto-start, start at login), so the real install keeps its own.
pub fn isolated() -> bool {
    std::env::var_os("ASPRENA_ISOLATED").is_some()
}

/// How often the loop runs at least while nothing moves: the controllers are read for the button
/// or the look that opens something. A press shorter than a tick can be missed.
const STILL_FPS: u32 = 30;
/// So long after a press (longer if a double press may take longer) the loop runs at its
/// full rate, for the second one of a double press.
const AFTER_PRESS: Duration = Duration::from_millis(600);

/// `still`: nothing moves but the pictures of the panels, so many times a second. The loop then
/// runs at a multiple of that: at another rate they would come unevenly.
fn loop_fps(target: u32, still: Option<u32>) -> u32 {
    let target = target.clamp(30, 144);
    still.map_or(target, |pictures| target.min(pictures.max(5) * STILL_FPS.div_ceil(pictures.max(5))))
}

/// Advances a panel's capture timestamp by one `interval` to avoid phase drift
/// against the main loop cadence, clamping to `now` after a stall or pause.
fn advance_capture_time(last: Instant, now: Instant, interval: Duration) -> Instant {
    let next = last + interval;
    if now.saturating_duration_since(next) >= interval {
        now
    } else {
        next
    }
}

/// What is done with a newer version once it is found.
#[derive(Clone, Copy, PartialEq)]
enum UpdateAim {
    Tell,
    Download,
    /// And put it in: Update was pressed.
    Install,
}

/// A look for an update, on its own thread.
struct UpdateLook {
    job: std::thread::JoinHandle<anyhow::Result<Option<String>>>,
    aim: UpdateAim,
    /// Where updating stood when it began.
    before: crate::state::UpdateUi,
}

/// Windows would keep a held button and its keys down after Asprena.
impl Drop for App {
    fn drop(&mut self) {
        self.release_desktop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugins_keyboard_gives_back_where_keys_went() {
        let s = |prev_open, prev_target| crate::deck::KbSession { prev_open, prev_target, owner: "p".into() };
        // Open before: its target comes back, whatever the default now.
        assert_eq!(target_after_session(Some(&s(true, KeyTarget::VrApp)), KeyTarget::Desktop), KeyTarget::VrApp);
        assert_eq!(target_after_session(Some(&s(true, KeyTarget::Desktop)), KeyTarget::VrApp), KeyTarget::Desktop);
        // Closed before (or no session): as for a newly opened keyboard.
        assert_eq!(target_after_session(Some(&s(false, KeyTarget::VrApp)), KeyTarget::Desktop), KeyTarget::Desktop);
        assert_eq!(target_after_session(None, KeyTarget::VrApp), KeyTarget::VrApp);
    }

    #[test]
    fn capture_interval_does_not_drift_to_20fps() {
        let interval = Duration::from_secs_f32(1.0 / 30.0);
        let tick = Duration::from_micros(16_600); // ~60.2 fps, slightly faster than 2x 30 fps
        let start = Instant::now();
        let mut last = start - Duration::from_secs(5);
        let mut captures = 0u32;
        for n in 0..60 {
            let now = start + tick * n;
            if now.saturating_duration_since(last) >= interval {
                last = advance_capture_time(last, now, interval);
                captures += 1;
            }
        }
        assert!((29..=31).contains(&captures), "expected ~30 captures in 60 ticks, got {captures}");
    }

    #[test]
    fn capture_interval_clamps_after_stall() {
        let interval = Duration::from_millis(33);
        let start = Instant::now();
        let now = start + Duration::from_secs(5);
        assert_eq!(advance_capture_time(start, now, interval), now);
    }

    #[test]
    fn the_loop_is_slower_only_while_nothing_moves() {
        assert_eq!(loop_fps(60, None), 60);
        assert_eq!(loop_fps(90, Some(30)), 30);
        assert_eq!(loop_fps(30, Some(30)), 30);
        assert_eq!((loop_fps(10, None), loop_fps(240, None)), (30, 144));
        // In step with the pictures of the panels.
        assert_eq!([5, 24, 45, 60, 144].map(|pictures| loop_fps(90, Some(pictures))), [30, 48, 45, 60, 90]);
        // The second press of a double press is still read at the full rate.
        assert!(AFTER_PRESS > Duration::from_millis(asprena_core::config::InputConfig::default().double_press_ms));
    }
    #[test]
    fn config_notice_waits_for_visible_vr() {
        assert!(!config_notice_visible(false, false, false), "not connected yet");
        assert!(!config_notice_visible(true, true, false), "headset in standby");
        assert!(config_notice_visible(true, false, false));
        assert!(config_notice_visible(false, false, true), "smoke render");
    }

    #[test]
    fn config_notice_text_is_short_localised_and_honest() {
        let ja = config_notice_text(
            &ConfigLoadNotice::FromBackup { dropped: Vec::new(), saves_held: false, damaged: true },
            Language::Ja,
        );
        assert_eq!(ja, "設定ファイルが壊れていたため、前の設定で起動しました");
        // Missing/unreadable primary: no claim of damage.
        let ja = config_notice_text(
            &ConfigLoadNotice::FromBackup { dropped: Vec::new(), saves_held: true, damaged: false },
            Language::Ja,
        );
        assert_eq!(ja, "前の設定で起動しました。保存は止めています");
        let en = config_notice_text(
            &ConfigLoadNotice::NewerVersion { saves_held: true },
            Language::En,
        );
        assert!(en.contains("newer version") && en.contains("not saved"), "{en}");
        let ja = config_notice_text(
            &ConfigLoadNotice::Salvaged {
                dropped: vec!["appearance.ui_scale".into(), "panels[0]".into()],
                saves_held: false,
            },
            Language::Ja,
        );
        assert!(ja.contains("2項目") && !ja.contains("ui_scale"), "{ja}");
        let en = config_notice_text(
            &ConfigLoadNotice::FromLastGood {
                dropped: vec!["general.language".into()],
                saves_held: true,
                damaged: false,
            },
            Language::En,
        );
        assert!(
            en.starts_with("Asprena started with the settings from the last clean startup")
                && en.contains("1 unreadable items")
                && en.contains("not saved"),
            "{en}"
        );
        let ja = config_notice_text(
            &ConfigLoadNotice::FromBackup {
                dropped: vec!["general.language".into()],
                saves_held: false,
                damaged: true,
            },
            Language::Ja,
        );
        assert!(ja.contains("前の設定で起動しました。読めなかった1項目は初期値です"), "{ja}");
    }
}
