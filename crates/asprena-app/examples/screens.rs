//! Draws every screen and every kind of control:
//! `cargo run --example screens [-- part of a name]` writes target/screens/<name>.png.

use std::path::{Path, PathBuf};

use asprena_app::render::CaptureImage;
use asprena_app::state::{AppState, BindingRow, CaptureStatus, InstallUi, KeyTarget, PluginView, SettingsTab, SourceInfo, SourceKind, SurfaceId, UpdateUi, VrStatus, WristMenuExtra};
use asprena_app::ui::icons::Icon;
use asprena_app::ui::own::{self, Screen};
use asprena_app::ui::parts;
use asprena_core::config::{AppPaths, CaptureSource, Config, Language, PanelConfig, WristMenuStyle};
use asprena_core::notifications::NotificationKind;
use asprena_core::pc_keyboard::{PcKind, PcSize};
use asprena_core::theme::ThemeMode;
use asprena_core::time::LocalTime;
use asprena_gui::{
    button, check, choice, color_choice, cut_label, field, fold, label, list, number, separator, slider, xy, Align, Color, Field, Gui, Layer, Number, PushButton,
    Shape, Slider, Stroke, Style,
};

/// What lies behind the see-through parts.
const BEHIND: [u8; 3] = [52, 60, 72];

struct Case {
    name: &'static str,
    id: SurfaceId,
    size: (u32, u32),
    ppp: f32,
    screen: Screen,
    prepare: fn(&mut AppState),
}

#[path = "sample/draw.rs"]
mod draw;
#[path = "sample/plugin.rs"]
mod sample;

fn main() -> anyhow::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("target/screens");
    std::fs::create_dir_all(&out)?;
    let wanted = std::env::args().nth(1).unwrap_or_default();
    for c in cases().iter().filter(|c| c.name.contains(&wanted)) {
        let pixels = draw::draw(c.id, c.screen, c.size, c.ppp, state(c), &CaptureImage::None)?;
        save(&out.join(format!("{}.png", c.name)), c.size, &pixels)?;
        println!("target/screens/{}.png", c.name);
    }
    Ok(())
}

fn shape(s: &mut AppState, style: WristMenuStyle, extra: Option<WristMenuExtra>) {
    s.set_language(Language::Ja);
    s.cfg.wrist_menu.style = style;
    s.wrist_menu_extra = extra;
    s.deck_visible = true;
    (s.battery.hmd, s.battery.left, s.battery.right) = (Some(0.86), Some(0.72), Some(1.0));
    s.media.title = "夜に聴く長い名前の曲 A long title".into();
    s.media.artist = "Someone".into();
    (s.media.duration_sec, s.media.position_sec, s.media.playing) = (200.0, 80.0, true);
    (s.perf.fps, s.perf.frame_ms_avg) = (89.6, 11.1);
    game_perf(s);
}

/// A game a little short of the headset's rate, on a 12 GB GPU.
fn game_perf(s: &mut AppState) {
    s.perf.game = asprena_core::stats::GameFigures { fps: Some(86.4), refresh_hz: Some(90.0), gpu_ms: Some(10.24) };
    s.perf.vram = Some((6_550_000_000, 12_884_901_888));
    s.perf.gpu_percent = Some(71.0);
    s.perf.cpu_percent = Some(23.0);
}


fn wall(s: &mut AppState, style: WristMenuStyle, y: f32) {
    shape(s, style, Some(WristMenuExtra::Media));
    s.cfg.appearance.wallpaper = icon();
    s.cfg.appearance.wallpaper_y = y;
}

fn cases() -> Vec<Case> {
    let case = |name, id, size, ppp, prepare| Case { name, id, size, ppp, screen: own::screen(id).expect("a screen"), prepare };
    let sheet = |name, size, ppp, screen| Case { screen, ..case(name, SurfaceId::Tutorial, size, ppp, |_| {}) };
    let watch = |name, prepare| case(name, SurfaceId::WristMenu, (800, 688), 2.0, prepare);
    let shaped = |name, size, prepare| case(name, SurfaceId::WristMenu, size, 2.0, prepare);
    let tutorial = |name, prepare| case(name, SurfaceId::Tutorial, (720, 520), 1.0, prepare);
    let center = |name, size, prepare| case(name, SurfaceId::Desktop, size, 1.0, prepare);
    let settings = |name, prepare| case(name, SurfaceId::Settings, (1120, 1000), 1.0, prepare);
    let panel = |name, prepare| case(name, SurfaceId::Panel(0), (1600, 900), 1.0, prepare);
    vec![
        sheet("text", (430, 330), 1.0, text),
        sheet("text-2x", (860, 660), 2.0, text),
        sheet("parts", (620, 520), 1.0, parts),
        sheet("controls", (620, 560), 1.0, controls),
        sheet("values", (620, 560), 1.0, values),
        sheet("fields", (620, 560), 1.0, fields),
        sheet("colour", (620, 560), 1.0, colour),
        case("laser", SurfaceId::Laser, (1024, 8), 1.0, |_| {}),
        sheet("cursor", (120, 60), 1.0, cursor),
        case("toasts", SurfaceId::Toast, (480, 620), 1.0, toasts),
        case("toasts-ja", SurfaceId::Toast, (480, 620), 1.0, |s| {
            s.set_language(Language::Ja);
            s.toast("長い通知", "通知の本文が長い時は、カードの幅で折り返して、四行までを見せます。それより長い文は最後に点を付けて切ります。".repeat(3), NotificationKind::Info);
        }),
        case("watch", SurfaceId::WristMenu, (800, 688), 2.0, |s| {
            s.wrist_menu_open = true;
            s.deck_visible = true;
            s.wrist_menu_extra = Some(WristMenuExtra::Notifications);
            toasts(s);
        }),
        watch("watch-media", |s| {
            s.wrist_menu_extra = Some(WristMenuExtra::Media);
            s.media.title = "曲の名前がとても長い時は途中で切って最後に点を付けて見せる A long title".into();
            s.media.artist = "Someone".into();
            s.media.duration_sec = 200.0;
            s.media.position_sec = 80.0;
            s.media.playing = true;
        }),
        shaped("shape-bar", (800, 688), |s| shape(s, WristMenuStyle::Bar, None)),
        shaped("shape-tall", (800, 736), |s| shape(s, WristMenuStyle::Tall, None)),
        shaped("shape-tall-media", (800, 736), |s| shape(s, WristMenuStyle::Tall, Some(WristMenuExtra::Media))),
        shaped("shape-narrow", (464, 868), |s| shape(s, WristMenuStyle::TallNarrow, None)),
        shaped("shape-narrow-media", (464, 868), |s| shape(s, WristMenuStyle::TallNarrow, Some(WristMenuExtra::Media))),
        shaped("shape-narrow-perf", (464, 868), |s| shape(s, WristMenuStyle::TallNarrow, Some(WristMenuExtra::Performance))),
        shaped("shape-narrow-12h", (464, 868), |s| {
            shape(s, WristMenuStyle::TallNarrow, Some(WristMenuExtra::Notifications));
            s.cfg.wrist_menu.clock_24h = false;
            toasts(s);
        }),
        shaped("shape-bar-12h", (800, 688), |s| {
            shape(s, WristMenuStyle::Bar, None);
            s.cfg.wrist_menu.clock_24h = false;
        }),
        watch("watch-perf", |s| {
            s.set_language(Language::Ja);
            s.wrist_menu_extra = Some(WristMenuExtra::Performance);
            (s.perf.fps, s.perf.frame_ms_avg) = (89.6, 11.1);
            game_perf(s);
            s.wrist_menu_edit = true;
        }),
        watch("watch-add", |s| {
            s.wrist_menu_extra = Some(WristMenuExtra::AddPanel);
            sources(s);
        }),
        watch("watch-wallpaper", |s| {
            s.wrist_menu_extra = Some(WristMenuExtra::Notifications);
            s.cfg.appearance.wallpaper = icon();
            s.cfg.appearance.wallpaper_dim = 0.3;
        }),
        case("keyboard", SurfaceId::Keyboard, (1600, 620), 1.0, |s| s.keyboard.jis_hardware = true),
        case("keyboard-full", SurfaceId::Keyboard, (2453, 620), 1.0, |s| {
            s.set_language(Language::Ja);
            s.cfg.keyboard.pc_size = PcSize::Full;
            s.keyboard.target = KeyTarget::VrApp;
            s.keyboard.caps_lock = true;
            s.keyboard.pc_mods.set(PcKind::Ctrl, true);
            s.keyboard.pc_locked.set(PcKind::Ctrl, true);
        }),
        case("keyboard-shift", SurfaceId::Keyboard, (1973, 620), 1.0, |s| {
            s.cfg.keyboard.pc_size = PcSize::Standard;
            s.keyboard.pc_mods.set(PcKind::Shift, true);
        }),
        tutorial("tutorial-1", |s| s.tutorial.step = 0),
        tutorial("tutorial-2", |s| s.tutorial.step = 1),
        tutorial("tutorial-2-off", |s| {
            s.tutorial.step = 1;
            s.cfg.wrist_menu.enabled = false;
        }),
        tutorial("tutorial-3", |s| s.tutorial.step = 2),
        tutorial("tutorial-3-done", |s| {
            (s.tutorial.step, s.deck_visible) = (2, true);
            s.tutorial.done_at = Some(std::time::Instant::now());
        }),
        tutorial("tutorial-4", |s| (s.tutorial.step, s.deck_visible) = (3, true)),
        tutorial("tutorial-5", |s| s.tutorial.step = 4),
        tutorial("tutorial-5-narrow", |s| {
            s.tutorial.step = 4;
            s.cfg.wrist_menu.style = WristMenuStyle::TallNarrow;
        }),
        tutorial("tutorial-5-en", |s| {
            s.set_language(Language::En);
            s.tutorial.step = 4;
        }),
        tutorial("tutorial-6", |s| s.tutorial.step = 5),
        tutorial("tutorial-7", |s| (s.tutorial.step, s.steamvr_keeps_from_game) = (6, Some(false))),
        tutorial("tutorial-7-en", |s| {
            s.set_language(Language::En);
            (s.tutorial.step, s.steamvr_keeps_from_game) = (6, Some(true));
        }),
        panel("panel", |_| {}),
        panel("panel-live", |s| {
            let p = &mut s.cfg.panels[0];
            p.title = "メモ帳 - 新しいファイル".into();
            (p.locked, p.pinned) = (true, true);
            (p.crop.left, p.crop.bottom) = (0.1, 0.2);
            s.panels[0].status = CaptureStatus::Live { width: 1920, height: 1080, fps: 59.7 };
        }),
        panel("panel-no-bar", |s| {
            s.cfg.panels[0].show_bar = false;
            s.panels[0].status = CaptureStatus::Error("gone".into());
        }),
        panel("panel-wallpaper", |s| {
            s.set_language(Language::Ja);
            s.panels[0].status = CaptureStatus::Paused;
            s.cfg.appearance.wallpaper = icon();
            s.cfg.appearance.wallpaper_dim = 0.3;
        }),
        settings("settings", |_| {}),
        settings("settings-general", |s| {
            s.set_language(Language::Ja);
            s.cfg.general.run_as_admin = true;
            s.cfg.general.write_logs = false;
            s.paths.portable = true;
        }),
        case("install-ja", SurfaceId::Desktop, (1280, 840), 1.0, |s| {
            s.set_language(Language::Ja);
            s.install = InstallUi { page: Some(true), plugins: vec![("asprena.vrchat", "install.plugin_vrchat", true), ("asprena.udp", "install.plugin_udp", false)], dir: r"C:\Program Files\Asprena".into(), ..Default::default() };
        }),
        settings("install-waiting-ja", |s| {
            s.set_language(Language::Ja);
            s.install = InstallUi { page: Some(true), busy: true, local_plugins: true, dir: r"C:\Program Files\Asprena".into(), ..Default::default() };
        }),
        case("install-done-ja", SurfaceId::Desktop, (1280, 840), 1.0, |s| {
            s.set_language(Language::Ja);
            s.install = InstallUi { page: Some(true), done: true, dir: r"C:\Program Files\Asprena".into(), ..Default::default() };
        }),
        case("install-small-failed-ja", SurfaceId::Desktop, (800, 480), 1.0, |s| {
            s.set_language(Language::Ja);
            let error = Some("確認の途中で exe の隣のファイルが変わったので、何も入れませんでした".into());
            s.install = InstallUi { page: Some(false), local_plugins: true, error, dir: r"C:\Program Files\Asprena".into(), ..Default::default() };
        }),
        settings("settings-admin-not-working-ja", |s| {
            s.set_language(Language::Ja);
            s.cfg.general.run_as_admin = true;
        }),
        settings("settings-not-installed-ja", |s| {
            s.set_language(Language::Ja);
            s.install = InstallUi { admin_allowed: false, offer: true, ..Default::default() };
            s.cfg.install_notice_closed = true;
        }),
        settings("settings-notices-ja", |s| {
            s.set_language(Language::Ja);
            s.install = InstallUi { admin_allowed: false, offer: true, ..Default::default() };
            s.update = UpdateUi::Found("0.2.0-beta.1".into());
        }),
        settings("settings-about-not-installed-ja", |s| {
            s.set_language(Language::Ja);
            s.settings_tab = SettingsTab::About;
            s.install = InstallUi { admin_allowed: false, offer: true, ..Default::default() };
            s.cfg.install_notice_closed = true;
        }),
        Case { size: (1120, 1300), ..settings("settings-appearance", |s| s.settings_tab = SettingsTab::Appearance) },
        Case {
            size: (1120, 1300),
            ..settings("settings-appearance-light", |s| {
                s.set_language(Language::Ja);
                s.settings_tab = SettingsTab::Appearance;
                s.cfg.appearance.theme = ThemeMode::Light;
                s.cfg.appearance.wallpaper = icon();
                s.refresh_theme();
            })
        },
        settings("settings-capture", |s| {
            s.settings_tab = SettingsTab::Panels;
            sources(s);
            s.cfg.panels.push(PanelConfig { source: s.sources[2].capture_source(), ..Default::default() });
        }),
        Case {
            size: (1120, 1100),
            ..settings("settings-panels", |s| {
                s.settings_tab = SettingsTab::Panels;
                let window = CaptureSource::Window { hwnd: 1, title: "Notes".into(), process: "app.exe".into() };
                s.cfg.panels.push(PanelConfig { id: "second".into(), title: "Notes".into(), source: window, pinned: true, locked: true, ..Default::default() });
                s.selected_panel = Some("second".into());
            })
        },
        Case {
            size: (1120, 1200),
            ..settings("settings-plugins", |s| {
                s.settings_tab = SettingsTab::Plugins;
                plugins(s);
                s.plugin_selected = Some(0);
            })
        },
        Case {
            size: (1120, 1300),
            ..settings("settings-plugins-ask", |s| {
                s.set_language(Language::Ja);
                s.settings_tab = SettingsTab::Plugins;
                plugins(s);
                s.plugin_selected = Some(1);
            })
        },
        Case {
            size: (1120, 1200),
            ..settings("settings-plugins-off", |s| {
                s.set_language(Language::Ja);
                s.settings_tab = SettingsTab::Plugins;
                plugins(s);
                s.cfg.plugins.enabled = false;
            })
        },
        Case { size: (1120, 1500), ..settings("settings-profiles", |s| {
            s.settings_tab = SettingsTab::General;
            s.cfg.profiles = ["Default", "Game", "Work"].map(|n| (n.to_string(), Default::default())).into();
            s.cfg.active_profile = "Game".into();
            s.profile_name_edit = "New".into();
            s.profile_files = Some(vec!["one.toml".into()]);
        }) },
        Case { size: (1120, 1500), ..settings("settings-profiles-ja", |s| {
            s.set_language(Language::Ja);
            s.settings_tab = SettingsTab::General;
            s.cfg.profiles = ["Default", "A", "B", "C", "D", "E", "F"].map(|n| (n.to_string(), Default::default())).into();
            s.profile_files = Some(Vec::new());
        }) },
        settings("settings-plugins-none", |s| s.settings_tab = SettingsTab::Plugins),
        settings("settings-panels-none", |s| {
            s.set_language(Language::Ja);
            s.settings_tab = SettingsTab::Panels;
            s.cfg.panels.clear();
        }),
        Case {
            size: (1120, 1900),
            ..settings("settings-input", |s| {
                s.settings_tab = SettingsTab::Input;
                let row = |key: &str, action: &str| BindingRow { key: key.into(), plugin: "Plugin".into(), action: action.into(), ..Default::default() };
                let binding = Some("left.x+hold(500)".to_string());
                s.binding_rows = vec![
                    BindingRow { binding: binding.clone(), is_default: true, shared_with_game: true, ..row("a", "Own button") },
                    BindingRow { binding: binding.clone(), error: Some("taken:Other".into()), ..row("b", "Changed") },
                    BindingRow { default_refused: true, ..row("c", "None") },
                    BindingRow { binding, ..row("d", "Recording") },
                ];
                s.binding_recording = Some(("d".into(), "left.x".into()));
                s.binding_drafts.insert("b".into(), "right.a".into());
            })
        },
        settings("settings-input-ja", |s| {
            s.set_language(Language::Ja);
            s.steamvr_keeps_from_game = Some(false);
            s.settings_tab = SettingsTab::Input;
        }),
        settings("settings-keyboard", |s| s.settings_tab = SettingsTab::Keyboard),
        // Higher than the real one, so that all of it shows.
        Case {
            size: (1120, 1400),
            ..settings("settings-wrist", |s| {
                s.set_language(Language::Ja);
                s.settings_tab = SettingsTab::WristMenu;
            })
        },
        settings("settings-notifications", |s| {
            s.settings_tab = SettingsTab::Notifications;
            toasts(s);
            for n in s.journal.history_mut() {
                n.timestamp = LocalTime::fixed(2026, 12, 17, 21, 30, 0);
            }
        }),
        settings("settings-notifications-none", |s| {
            s.set_language(Language::Ja);
            s.settings_tab = SettingsTab::Notifications;
            s.cfg.notifications.sound = false;
        }),
        Case { size: (1120, 1500), ..settings("settings-performance", |s| {
            s.settings_tab = SettingsTab::About;
            s.perf.measuring = true;
            s.perf.fps = 89.6;
            game_perf(s);
        }) },
        settings("settings-changelog-ja", |s| {
            s.set_language(Language::Ja);
            s.settings_tab = SettingsTab::About;
            s.changelog_open = true;
        }),
        settings("settings-about", |s| s.settings_tab = SettingsTab::About),
        settings("settings-about-new-version-ja", |s| {
            s.set_language(Language::Ja);
            s.settings_tab = SettingsTab::About;
            s.update = UpdateUi::AfterVr("0.2.0-beta.1".into());
        }),
        settings("settings-unsaved", |s| {
            s.set_language(Language::Ja);
            s.dirty = true;
            s.settings_tab = SettingsTab::About;
        }),
        center("control-center", (1280, 840), |_| {}),
        center("control-center-vr", (1280, 840), |s| {
            s.set_language(Language::Ja);
            s.vr = VrStatus::Connected;
            s.perf.fps = 89.6;
            s.keyboard_open = true;
            s.settings_tab = SettingsTab::Plugins;
        }),
        shaped("wall-bar", (800, 688), |s| wall(s, WristMenuStyle::Bar, 0.5)),
        shaped("wall-bar-top", (800, 688), |s| wall(s, WristMenuStyle::Bar, 0.0)),
        shaped("wall-tall", (800, 736), |s| wall(s, WristMenuStyle::Tall, 0.5)),
        shaped("wall-narrow", (464, 868), |s| wall(s, WristMenuStyle::TallNarrow, 0.5)),
        center("control-center-low", (900, 420), |s| s.vr = VrStatus::Waiting),
    ]
}

fn plugins(s: &mut AppState) {
    let view = |id| PluginView::new(sample::manifest(id), true, Default::default());
    s.plugins = vec![
        PluginView { running: true, revocable: true, admin: true, input_send: true, log: vec!["line".into()], ..view("one") },
        PluginView { unapproved: Some(true), admin: true, layout: true, ..view("two") },
        PluginView { error: Some("It stopped.".into()), ..view("three") },
    ];
}

/// Any picture will do as a wallpaper (ASPRENA_WALLPAPER: another one).
fn icon() -> String {
    if let Ok(path) = std::env::var("ASPRENA_WALLPAPER") {
        return path;
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons/asprena.png").to_string_lossy().into()
}

fn sources(s: &mut AppState) {
        for (i, title) in ["Display 2", "A window with a very long title that does not fit into the row of the list at all", "メモ帳", "Browser", "Editor", "Music"].into_iter().enumerate() {
            s.sources.push(SourceInfo {
                kind: if i == 0 { SourceKind::Monitor } else { SourceKind::Window },
                title: title.into(),
                detail: "app.exe".into(),
                width: 1920,
                height: 1080,
                primary: false,
                hwnd: 100 + i as u64,
                monitor_index: 1,
                monitor_device: String::new(),
                process: String::new(),
            });
        }
}

fn toasts(s: &mut AppState) {
    s.toast("Saved", "The settings were saved.", NotificationKind::Success);
    s.toast("Low battery", "The left controller has 12 % left. Charge it soon, or turn it off while you do not use it.", NotificationKind::Warning);
    s.toast("Plugin", "word ".repeat(80), NotificationKind::Plugin);
}

const CURSORS: [(f32, f32); 3] = [(20.0, 20.0), (50.3, 30.7), (90.5, 25.5)];

/// The dots where the hands point, as `Own::build` draws them.
fn cursor(g: &mut Gui, _: &mut AppState, _: SurfaceId) {
    let screen = g.screen;
    let p = &mut g.part("cursor", Layer::MAIN, screen);
    for (x, y) in CURSORS {
        p.paint(Shape::circle_filled(xy(x, y), 7.0, Color::white(230)));
        p.paint(Shape::circle_stroke(xy(x, y), 7.0, Stroke::new(2.0, Color::black(160))));
    }
}

const TEXT_SIZES: [f32; 5] = [12.0, 13.0, 14.0, 18.0, 24.0];
const TEXTS: [&str; 2] = ["Settings 12:34 (AVgjy)", "設定 音量とキーボード"];

/// The letters themselves: the same texts at the same places.
fn text(g: &mut Gui, _: &mut AppState, _: SurfaceId) {
    let screen = g.screen;
    let p = &mut g.part("text", Layer::MAIN, screen);
    text_places(|x, y, text, size, mono| {
        let style = Style { mono, ..Style::size(size).color(Color::WHITE) };
        p.text_at(xy(x, y), (Align::Min, Align::Min), style.of(text));
    });
}

fn text_places(mut put: impl FnMut(f32, f32, &str, f32, bool)) {
    let mut y = 10.0;
    for size in TEXT_SIZES {
        for text in TEXTS {
            put(10.0, y, text, size, false);
            y += size * 1.5;
        }
    }
    put(10.0, y, "Consolas 0123 {}", 13.0, true);
}

/// Icons, buttons and labels.
fn parts(g: &mut Gui, state: &mut AppState, _: SurfaceId) {
    let theme = state.theme;
    let area = g.screen.inset(12.0);
    let p = &mut g.part("parts", Layer::MAIN, area);
    for row in Icon::ALL.chunks(13) {
        p.row(|p| {
            for (i, icon) in row.iter().enumerate() {
                parts::icon_button(p, &theme, *icon, 36.0, "", i % 5 == 0);
            }
        });
    }
    p.row(|p| {
        parts::label_icon(p, Icon::Monitor, 18.0, parts::accent(&theme, 0.8));
        label(p, "Monitor");
        button(p, "Button");
        button(p, PushButton { low: true, ..PushButton::of("small") });
        choice(p, true, "Chosen");
        choice(p, false, "Other");
    });
    p.only_if(false, |p| {
        p.row(|p| {
            label(p, "Off");
            button(p, "Button");
            choice(p, true, "Chosen");
        });
    });
    let wide = PushButton::of(Style::size(18.0).of("Wide"));
    button(p, PushButton { least: xy(200.0, 44.0), fill: Some(parts::accent(&theme, 0.3)), rounding: Some(9.0), ..wide });
    label(p, Style::size(13.0).color(parts::dim(&theme, 1.0)).of(PROSE));
    cut_label(p, PROSE);
}

/// Switches, boxes, cards and the like.
fn controls(g: &mut Gui, state: &mut AppState, _: SurfaceId) {
    let theme = state.theme;
    let (mut on, mut off) = (true, false);
    let area = g.screen.inset(12.0);
    let p = &mut g.part("controls", Layer::MAIN, area);
    parts::section(p, &theme, "Section", |p| {
        parts::plain_toggle(p, &theme, "On", "A hint below the title.", &mut on);
        parts::plain_toggle(p, &theme, "Off", "", &mut off);
        separator(p);
        p.row(|p| {
            parts::switch(p, &mut on, &theme);
            parts::switch(p, &mut off, &theme);
            parts::color_button(p, Color::rgb(90, 160, 240), 28.0, "");
            parts::status_dot(p, parts::accent(&theme, 1.0), 14.0);
            check(p, &mut on, "Checked");
            check(p, &mut off, "");
            label(p, Style::STRONG.of("Strong"));
        });
    });
    p.stack(|p| {
        p.set_width(220.0);
        parts::nav_button(p, &theme, Icon::Monitor, "Chosen", true, 38.0);
        parts::nav_button(p, &theme, Icon::Monitor, "Other", false, 38.0);
    });
    fold(p, "Closed", |p| label(p, "never seen"));
}

/// Sliders, numbers and lists; one list is open.
fn values(g: &mut Gui, state: &mut AppState, _: SurfaceId) {
    let theme = state.theme;
    let area = g.screen.inset(12.0);
    let p = &mut g.part("values", Layer::MAIN, area);
    parts::section(p, &theme, "Values", |p| {
        parts::slider_f32(p, &theme, "Size", &mut 0.35, 0.35, 0.0..=1.0, "");
        parts::slider_f32(p, &theme, "Angle", &mut 40.0, 40.0, -90.0..=90.0, "°");
        parts::slider_u32(p, &theme, "Frames", &mut 60, 60, 10..=90, " fps");
        parts::combo(p, &theme, "Language", &mut 1, 1, &LISTED);
        p.row(|p| {
            slider(p, &mut 3.5, Slider { suffix: " m", ..Slider::of(0.0..=10.0) });
            number(p, &mut 12_i64, Number { suffix: " ms", ..Number::any::<i64>() });
        });
    });
    p.row(|p| {
        let opened = p.name("open").with("list");
        if !p.gui.is_popup_open(opened) {
            p.gui.toggle_popup(opened);
        }
        list(p, "open", "Two", 150.0, |p| {
            for (i, text) in LISTED {
                choice(p, i == 1, text);
            }
        });
    });
}

const LISTED: [(i32, &str); 3] = [(0, "One"), (1, "Two"), (2, "日本語")];

/// Fields to type into; the last one is in use.
fn fields(g: &mut Gui, _: &mut AppState, _: SurfaceId) {
    let area = g.screen.inset(12.0);
    let p = &mut g.part("fields", Layer::MAIN, area);
    field(p, &mut "A panel".to_string(), Field::USUAL);
    field(p, &mut "left.y hold 0.4".to_string(), Field { mono: true, width: 360.0, ..Field::USUAL });
    field(p, &mut PROSE.to_string(), Field { width: 180.0, ..Field::USUAL });
    field(p, &mut "0.35".to_string(), Field { size: Some(xy(78.0, 30.0)), align: Align::Max, ..Field::USUAL });
    let used = field(p, &mut "Opens the 手首のメニュー".to_string(), Field::USUAL).answer.id;
    p.gui.focus(used);
}

/// Labels that go on below, and choosing a colour.
fn colour(g: &mut Gui, _: &mut AppState, _: SurfaceId) {
    let area = g.screen.inset(12.0);
    let p = &mut g.part("colour", Layer::MAIN, area);
    p.lines(|p| {
        label(p, Style::STRONG.of("Wrist menu — Open"));
        label(p, Style::MONO.of("left.y hold 0.4"));
        label(p, PROSE);
        button(p, "Button");
    });
    let panel = color_choice(p, &mut Color::rgb(96, 178, 255)).answer.id.with("list");
    if !p.gui.is_popup_open(panel) {
        p.gui.toggle_popup(panel);
    }
}

const PROSE: &str = "Shows the windows you choose as panels in VR. 選んだウィンドウを VR の中にパネルとして出します。 Grab a panel by its bar to move it.";

fn state(c: &Case) -> AppState {
    let dir = |s: &str| PathBuf::from(s);
    let paths = AppPaths {
        config_dir: dir(r"%APPDATA%\Asprena"),
        data_dir: dir(r"%LOCALAPPDATA%\Asprena"),
        log_dir: dir(r"%LOCALAPPDATA%\Asprena\logs"),
        plugin_dir: dir(r"%APPDATA%\Asprena\plugins"),
        assets_dir: dir("assets"),
        portable: false,
        exe_dir: dir(r"C:\Program Files\Asprena"),
    };
    let mut s = AppState::new(Config::default(), paths, None);
    s.now = LocalTime::fixed(2026, 12, 17, 21, 30, 0);
    s.deck_visible = true;
    if let SurfaceId::Panel(i) = c.id {
        s.pointer.active = true;
        s.pointer.panel = Some(i);
        s.pointer.surface = Some(c.id);
        s.pointer.uv = glam::Vec2::new(0.62, 0.45);
    }
    if c.name.starts_with("tutorial") {
        // As for someone new, but for the language.
        s.set_language(Language::Ja);
        s.deck_visible = false;
    }
    (c.prepare)(&mut s);
    let now = s.now;
    s.journal.history_mut().iter_mut().for_each(|n| n.timestamp = now);
    s
}

/// Over a plain colour.
fn save(path: &Path, (w, h): (u32, u32), pixels: &[u8]) -> anyhow::Result<()> {
    let over = |p: &[u8]| {
        let mix = |i: usize| (u32::from(p[i]) + u32::from(BEHIND[i]) * (255 - u32::from(p[3])) / 255).min(255) as u8;
        [mix(0), mix(1), mix(2), 255]
    };
    let pixels: Vec<u8> = pixels.chunks_exact(4).flat_map(over).collect();
    asprena_app::imaging::save_png(path, w, h, &pixels)
}
