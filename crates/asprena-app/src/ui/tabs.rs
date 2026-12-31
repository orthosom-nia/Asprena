//! The tabs of the settings: their list on the left and what they show. The settings screen
//! and the control center have both.
use asprena_core::theme::Theme;
use asprena_gui::Part;

use super::icons::Icon;
use super::parts;
use crate::state::{AppState, SettingsTab};

mod about;
pub mod appearance;
mod capture;
mod changelog;
mod general;
mod input;
mod keyboard;
mod notifications;
mod panels;
mod performance;
mod plugins;
mod profiles;
mod wrist_menu;

/// `height` of one row.
pub fn list(p: &mut Part, state: &mut AppState, theme: &Theme, height: f32) {
    for tab in SettingsTab::ALL {
        if parts::nav_button(p, theme, tab_icon(tab), state.t(tab.key()), state.settings_tab == tab, height).clicked {
            state.settings_tab = tab;
            state.changelog_open = false;
        }
    }
}

pub fn contents(p: &mut Part, state: &mut AppState, tab: SettingsTab) {
    let theme = &state.theme.clone();
    // Room for the scroll bar on the right, so cards are not cut off.
    let width = (p.width() - 18.0).max(120.0);
    p.set_width(width);
    super::install::notice(p, state, theme);
    match tab {
        SettingsTab::General => general::general(p, state, theme),
        SettingsTab::Appearance => appearance::appearance(p, state, theme),
        SettingsTab::Panels => panels::panels(p, state, theme),
        SettingsTab::Plugins => plugins::plugins(p, state, theme),
        SettingsTab::Input => input::input(p, state, theme),
        SettingsTab::Keyboard => keyboard::keyboard(p, state, theme),
        SettingsTab::WristMenu => wrist_menu::wrist_menu(p, state, theme),
        SettingsTab::Notifications => notifications::notifications(p, state, theme),
        SettingsTab::About if state.changelog_open => changelog::changelog(p, state, theme),
        SettingsTab::About => about::about(p, state, theme),
    }
}

/// The words of the chosen language, while parts of `state` change.
fn texts(state: &AppState) -> impl Fn(&'static str) -> &'static str {
    let language = state.language;
    move |key| asprena_core::i18n::tr(language, key)
}

pub fn tab_icon(tab: SettingsTab) -> Icon {
    match tab {
        SettingsTab::General => Icon::Settings,
        SettingsTab::Appearance => Icon::Sparkle,
        SettingsTab::Panels => Icon::Grid,
        SettingsTab::Input => Icon::Gamepad,
        SettingsTab::Keyboard => Icon::Keyboard,
        SettingsTab::WristMenu => Icon::WristMenu,
        SettingsTab::Notifications => Icon::Bell,
        SettingsTab::Plugins => Icon::Plug,
        SettingsTab::About => Icon::Info,
    }
}

// Out here, not in `tests`: there the path would go through `ui/tabs/tests/`, a folder that
// does not exist, which only Windows lets pass.
#[cfg(test)]
#[path = "../../examples/sample/plugin.rs"]
mod sample;

#[cfg(test)]
mod tests {
    use asprena_core::config::{Config, PanelConfig};
    use asprena_core::plugin::PluginSettingValue;
    use asprena_gui::xy;

    use super::*;
    use crate::state::{BindingRow, PluginView, SourceInfo, SourceKind, SurfaceId, UiAction};
    use crate::ui::{clicks, settings};

    /// Clicks on all of a tab in the settings.
    fn its_buttons_work(tab: SettingsTab, size: (u32, u32), prepare: fn(&mut AppState)) {
        let mut state = clicks::state();
        state.settings_tab = tab;
        prepare(&mut state);
        let places = (0..size.1 / 12 - 8).flat_map(|y| (0..20).map(move |x| xy((x * 3 + y % 3) as f32 * 23.0 + 226.3, y as f32 * 12.0 + 66.3)));
        let (start, selected_panel, plugin_selected) = (state.cfg.clone(), state.selected_panel.clone(), state.plugin_selected);
        let text = |c: &Config| format!("{c:#?}");
        let before = text(&start);
        let done = |s: &mut AppState| {
            let changed = text(&std::mem::replace(&mut s.cfg, start.clone())) != before;
            s.refresh_theme();
            let did = [!std::mem::take(&mut s.actions).is_empty(), changed, std::mem::take(&mut s.dirty), std::mem::take(&mut s.wrist_menu_edit), std::mem::take(&mut s.changelog_open)];
            let chosen = (std::mem::replace(&mut s.selected_panel, selected_panel.clone()), std::mem::replace(&mut s.plugin_selected, plugin_selected));
            did.contains(&true) || chosen != (selected_panel.clone(), plugin_selected)
        };
        let clicks = clicks::count((SurfaceId::Settings, settings::settings), size, 1.0, state, places, done);
        println!("{tab:?}: {clicks} clicks");
        assert!(clicks > 10, "{clicks}");
    }

    /// A number that is typed is not lost when something appears above it, nor when the click that
    /// ends it shows another plugin or another tab.
    #[test]
    fn a_typed_number_is_taken() {
        use crate::ui::own::Own;
        use asprena_gui::text::FixedWidth;
        use asprena_gui::{Button, Event, Hand, Text};

        fn click(own: &mut Own, s: &mut AppState, at: asprena_gui::Xy) {
            let button = |pressed| Event::PointerButton { hand: Hand::MOUSE, pos: at, button: Button::Primary, pressed };
            for events in [vec![Event::PointerMoved(Hand::MOUSE, at)], vec![button(true)], vec![button(false)], vec![]] {
                own.build(s, (1600, 1600), 1.0, true, events, &[], 0.0);
            }
        }
        let start = || {
            let mut s = clicks::state();
            s.settings_tab = SettingsTab::Plugins;
            s.plugins = ["one", "two"].map(|id| PluginView::new(sample::manifest(id), true, Default::default())).into();
            s.plugin_selected = Some(0);
            let mut own = Own::new(SurfaceId::Settings, settings::settings, Text::shared(FixedWidth));
            for _ in 0..3 {
                own.build(&mut s, (1600, 1600), 1.0, true, vec![], &[], 0.0);
            }
            (s, own)
        };
        let places: Vec<_> = start().1.pressable().map(|r| r.middle()).collect();
        let that = |does: fn(&AppState, &Own) -> bool| {
            let found = places.iter().copied().find(|at| {
                let (mut s, mut own) = start();
                click(&mut own, &mut s, *at);
                does(&s, &own)
            });
            found.expect("something does it")
        };
        let number = that(|_, own| own.wants_keyboard());
        for elsewhere in [that(|s, _| s.plugin_selected == Some(1)), that(|s, _| s.settings_tab == SettingsTab::General)] {
            let (mut s, mut own) = start();
            click(&mut own, &mut s, number);
            s.plugins[0].error = Some("It stopped.".into());
            own.build(&mut s, (1600, 1600), 1.0, true, vec![Event::Text("7".into())], &[], 0.0);
            assert!(own.wants_keyboard());
            s.actions.clear();
            click(&mut own, &mut s, elsewhere);
            assert!(matches!(&s.actions[..], [UiAction::SetPluginSetting(id, ..)] if id == "one"), "{:?}", s.actions);
        }
    }

    #[test]
    fn general() {
        its_buttons_work(SettingsTab::General, (1600, 1000), |_| {});
        its_buttons_work(SettingsTab::General, (1600, 1000), |s| s.cfg.general.run_as_admin = true);
    }

    /// A copy that is not installed: admin mode cannot be switched, only installed for; the
    /// About tab installs, also after the notice was put away.
    #[test]
    fn a_copy_that_is_not_installed() {
        use crate::ui::own::Own;
        use asprena_gui::{text::FixedWidth, Button, Event, Hand, Text};

        let pressed = |tab: SettingsTab, allowed: bool| {
            let start = || {
                let mut s = clicks::state();
                s.settings_tab = tab;
                s.cfg.general.run_as_admin = true;
                s.install.admin_allowed = allowed;
                s.install.offer = !allowed;
                s.cfg.install_notice_closed = true;
                let mut own = Own::new(SurfaceId::Settings, settings::settings, Text::shared(FixedWidth));
                for _ in 0..3 {
                    own.build(&mut s, (1600, 1900), 1.0, true, vec![], &[], 0.0);
                }
                (s, own)
            };
            let places: Vec<_> = start().1.pressable().map(|r| r.middle()).collect();
            let mut done = Vec::new();
            for at in places {
                let (mut s, mut own) = start();
                let button = |pressed| Event::PointerButton { hand: Hand::MOUSE, pos: at, button: Button::Primary, pressed };
                for events in [vec![Event::PointerMoved(Hand::MOUSE, at)], vec![button(true)], vec![button(false)], vec![]] {
                    own.build(&mut s, (1600, 1900), 1.0, true, events, &[], 0.0);
                }
                done.append(&mut s.actions);
            }
            let opens = done.iter().filter(|a| matches!(a, UiAction::OpenInstall)).count();
            let switches = done.iter().filter(|a| matches!(a, UiAction::SetRunAsAdmin(_))).count();
            (opens, switches)
        };
        // On without admin rights: the switch, and the button that sets it up again.
        let switches = if crate::elevation::is_elevated() { 1 } else { 2 };
        assert_eq!(pressed(SettingsTab::General, true), (0, switches));
        assert_eq!(pressed(SettingsTab::General, false), (1, 0));
        assert_eq!(pressed(SettingsTab::About, true), (0, 0));
        assert_eq!(pressed(SettingsTab::About, false), (1, 0));
    }

    /// A new version: the notice on every tab updates or is put away, until another one is out.
    #[test]
    fn a_new_version_is_told() {
        use crate::state::UpdateUi;
        use crate::ui::own::Own;
        use asprena_gui::{text::FixedWidth, Button, Event, Hand, Text};

        let start = |update: UpdateUi, later: Option<&str>| {
            let mut s = clicks::state();
            s.settings_tab = SettingsTab::Appearance;
            s.update = update;
            // Beside the notice of a copy that is not installed.
            s.install.offer = true;
            s.update_later = later.map(Into::into);
            let mut own = Own::new(SurfaceId::Settings, settings::settings, Text::shared(FixedWidth));
            for _ in 0..3 {
                own.build(&mut s, (1600, 1900), 1.0, true, vec![], &[], 0.0);
            }
            (s, own)
        };
        let results = |update: UpdateUi, later: Option<&str>| {
            let places: Vec<_> = start(update.clone(), later).1.pressable().map(|r| r.middle()).collect();
            let (mut updates, mut put_away, mut closes) = (0, 0, 0);
            for at in places {
                let (mut s, mut own) = start(update.clone(), later);
                let button = |pressed| Event::PointerButton { hand: Hand::MOUSE, pos: at, button: Button::Primary, pressed };
                for events in [vec![Event::PointerMoved(Hand::MOUSE, at)], vec![button(true)], vec![button(false)], vec![]] {
                    own.build(&mut s, (1600, 1900), 1.0, true, events, &[], 0.0);
                }
                if s.actions.iter().any(|a| matches!(a, UiAction::InstallUpdate)) {
                    assert_eq!(s.settings_tab, SettingsTab::About);
                    updates += 1;
                }
                closes += s.actions.iter().filter(|a| matches!(a, UiAction::CloseInstallNotice)).count();
                put_away += usize::from(s.update_later.as_deref() == Some("9.0.0") && later != Some("9.0.0"));
            }
            assert_eq!(closes, 1);
            (updates, put_away)
        };
        assert_eq!(results(UpdateUi::Latest, None), (0, 0));
        assert_eq!(results(UpdateUi::Found("9.0.0".into()), None), (1, 1));
        assert_eq!(results(UpdateUi::Ready("9.0.0".into()), Some("8.0.0")), (1, 1));
        assert_eq!(results(UpdateUi::Ready("9.0.0".into()), Some("9.0.0")), (0, 0));
    }

    /// The install screen takes the whole window: only its own controls are there.
    #[test]
    fn installing_takes_the_whole_window() {
        use crate::ui::{control_center, own::Own};
        use asprena_gui::{text::FixedWidth, Button, Event, Hand, Text};
        for (id, screen) in [(SurfaceId::Settings, settings::settings as crate::ui::own::Screen), (SurfaceId::Desktop, control_center::control_center)] {
            let pressable = |busy: bool| {
                let mut s = clicks::state();
                s.install.page = Some(true);
                s.install.busy = busy;
                s.install.plugins = vec![("asprena.udp", "install.plugin_udp", true)];
                let mut own = Own::new(id, screen, Text::shared(FixedWidth));
                for _ in 0..3 {
                    own.build(&mut s, (1280, 840), 1.0, true, vec![], &[], 0.0);
                }
                own.pressable().count()
            };
            // Admin mode too, a plugin, install, cancel; none while Windows asks.
            assert_eq!([pressable(false), pressable(true)], [4, 0], "{id:?}");
            // Installed: "restart", and "close" for leaving without
            // restarting (the finished screen is not a dead end).
            let places = {
                let mut s = clicks::state();
                (s.install.page, s.install.done) = (Some(true), true);
                let mut own = Own::new(id, screen, Text::shared(FixedWidth));
                for _ in 0..3 {
                    own.build(&mut s, (1280, 840), 1.0, true, vec![], &[], 0.0);
                }
                own.pressable().map(|r| r.middle()).collect::<Vec<_>>()
            };
            assert_eq!(places.len(), 2, "{id:?}");
            let mut actions = Vec::new();
            for place in places {
                let mut s = clicks::state();
                (s.install.page, s.install.done) = (Some(true), true);
                let mut own = Own::new(id, screen, Text::shared(FixedWidth));
                for _ in 0..3 {
                    own.build(&mut s, (1280, 840), 1.0, true, vec![], &[], 0.0);
                }
                let button = |pressed| Event::PointerButton { hand: Hand::MOUSE, pos: place, button: Button::Primary, pressed };
                for events in [vec![Event::PointerMoved(Hand::MOUSE, place)], vec![button(true)], vec![button(false)], vec![]] {
                    own.build(&mut s, (1280, 840), 1.0, true, events, &[], 0.0);
                }
                actions.extend(s.actions);
            }
            actions.sort_by_key(|a| format!("{a:?}"));
            assert_eq!(actions, [UiAction::CloseInstall, UiAction::RestartInstalled], "{id:?}");
        }
    }

    #[test]
    fn appearance() {
        its_buttons_work(SettingsTab::Appearance, (1600, 1300), |_| {});
    }

    /// Displays and windows to add, below the panels.
    #[test]
    fn adding_panels() {
        its_buttons_work(SettingsTab::Panels, (1600, 1100), |s| {
            s.cfg.panels.clear();
            s.sources.extend((0..12).map(|i| SourceInfo {
                kind: SourceKind::Window,
                title: format!("Window {i}"),
                detail: "app.exe".into(),
                width: 800,
                height: 600,
                primary: false,
                hwnd: 100 + i,
                monitor_index: 0,
                monitor_device: String::new(),
                process: "app.exe".into(),
            }));
        });
    }

    /// Every kind of row: the plugin's own buttons, the user's, none, and one being recorded.
    fn bindings(s: &mut AppState) {
        s.binding_rows = (0..4)
            .map(|i| BindingRow {
                key: format!("plugin:test/{i}"),
                plugin: "Test".into(),
                action: format!("Action {i}"),
                binding: (i != 2).then(|| "left.x+hold(500)".into()),
                is_default: i == 0,
                default_refused: i == 2,
                shared_with_game: i == 1,
                error: (i == 1).then(|| "taken:Other".into()),
            })
            .collect();
        s.binding_recording = Some(("plugin:test/3".into(), "left.x".into()));
    }

    /// Two, one of them moved by hand.
    fn two_panels(s: &mut AppState) {
        let hand = Some([0.0, 1.0, -1.0, 0.0, 0.0, 0.0, 1.0]);
        let second = PanelConfig { id: "second".into(), title: "Second".into(), pinned: true, locked: true, local_pose: hand, ..Default::default() };
        s.cfg.panels = vec![PanelConfig::default(), second];
        s.selected_panel = Some("second".into());
    }

    #[test]
    fn panels() {
        its_buttons_work(SettingsTab::Panels, (1600, 1100), two_panels);
    }

    /// Running, with a log; the other two not approved and stopped by an error.
    fn three_plugins(s: &mut AppState) {
        let view = |id| PluginView::new(sample::manifest(id), true, Default::default());
        let log = (0..3).map(|i| format!("line {i}")).collect();
        let changed = [("whole".to_string(), PluginSettingValue::Integer(60))].into();
        s.plugins = vec![
            PluginView { running: true, revocable: true, admin: true, input_send: true, log, settings: changed, ..view("one") },
            PluginView { unapproved: Some(true), admin: true, layout: true, ..view("two") },
            PluginView { error: Some("It stopped.".into()), ..view("three") },
        ];
        s.plugin_selected = Some(0);
    }

    #[test]
    fn plugins() {
        its_buttons_work(SettingsTab::Plugins, (1600, 1100), |_| {});
        its_buttons_work(SettingsTab::Plugins, (1600, 1200), three_plugins);
        its_buttons_work(SettingsTab::Plugins, (1600, 1200), |s| {
            three_plugins(s);
            s.plugin_selected = Some(1);
        });
    }

    /// Then only the buttons above them react.
    #[test]
    fn plugins_are_greyed_while_all_are_off() {
        use crate::ui::own::Own;
        use asprena_gui::{text::FixedWidth, Text};
        let pressable = |prepare: fn(&mut AppState), on| {
            let mut s = clicks::state();
            s.settings_tab = SettingsTab::Plugins;
            prepare(&mut s);
            s.cfg.plugins.enabled = on;
            let mut own = Own::new(SurfaceId::Settings, settings::settings, Text::shared(FixedWidth));
            for _ in 0..3 {
                own.build(&mut s, (1600, 1600), 1.0, true, vec![], &[], 0.0);
            }
            let n = own.pressable().count();
            n
        };
        assert_eq!(pressable(three_plugins, false), pressable(|_| {}, false));
        assert!(pressable(three_plugins, true) > pressable(|_| {}, true));
    }

    /// More than fit in the list, and files to import.
    #[test]
    fn profiles() {
        its_buttons_work(SettingsTab::General, (1600, 1600), |s| {
            s.cfg.profiles = ["Default", "A", "B", "C", "D", "E", "F"].map(|n| (n.to_string(), Default::default())).into();
            s.cfg.active_profile = "A".into();
            s.profile_name_edit = " New ".into();
            s.profile_files = Some(vec!["one.toml".into(), "two.toml".into()]);
        });
    }

    #[test]
    fn input() {
        its_buttons_work(SettingsTab::Input, (1600, 1000), |_| {});
        // So high that nothing has to scroll.
        its_buttons_work(SettingsTab::Input, (1600, 1900), bindings);
    }

    /// What is typed becomes a draft, and the button beside it sends that.
    #[test]
    fn a_binding_can_be_typed() {
        use crate::ui::own::Own;
        use asprena_gui::{text::FixedWidth, Button, Event, Hand, Text};

        let mut s = clicks::state();
        s.settings_tab = SettingsTab::Input;
        bindings(&mut s);
        s.binding_rows.truncate(1);
        let mut own = Own::new(SurfaceId::Settings, settings::settings, Text::shared(FixedWidth));
        let mut time = 0.0;
        let mut step = |s: &mut AppState, events| {
            time += 0.4;
            own.build(s, (1600, 1900), 1.0, true, events, &[], time);
            // The lowest thing right of the list of tabs: the title of the details, while they are closed.
            own.pressable().filter(|r| r.left > 225.0).map(|r| r.middle()).max_by(|a, b| a.y.total_cmp(&b.y))
        };
        let button = |pos, pressed| Event::PointerButton { hand: Hand::MOUSE, pos, button: Button::Primary, pressed };
        step(&mut s, vec![]);
        let details = step(&mut s, vec![]).unwrap();
        for events in [vec![Event::PointerMoved(Hand::MOUSE, details), button(details, true)], vec![button(details, false)], vec![], vec![]] {
            step(&mut s, events);
        }
        // From the bottom up, until the field is hit.
        let hit = (0..180).map(|y| xy(300.0, 1890.0 - 10.0 * y as f32)).find(|&at| {
            step(&mut s, vec![Event::PointerMoved(Hand::MOUSE, at), button(at, true)]);
            step(&mut s, vec![button(at, false)]);
            s.actions.clear();
            step(&mut s, vec![Event::Text("z".into())]);
            !s.binding_drafts.is_empty()
        });
        let at = hit.expect("a field");
        let draft = s.binding_drafts["plugin:test/0"].clone();
        assert_eq!(draft.replace('z', ""), "left.x+hold(500)");
        for x in (640..900).step_by(10) {
            let at = xy(x as f32, at.y);
            step(&mut s, vec![Event::PointerMoved(Hand::MOUSE, at), button(at, true)]);
            step(&mut s, vec![button(at, false)]);
        }
        assert!(s.actions.contains(&UiAction::BindingSet("plugin:test/0".into(), draft)), "{:?}", s.actions);
    }

    #[test]
    fn keyboard() {
        its_buttons_work(SettingsTab::Keyboard, (1600, 1000), |_| {});
    }

    #[test]
    fn wrist_menu() {
        its_buttons_work(SettingsTab::WristMenu, (1600, 1000), |_| {});
    }

    /// Places set by hand lie between the steps of the sliders.
    #[test]
    fn showing_a_tab_changes_nothing() {
        use crate::ui::own::Own;
        use asprena_gui::{text::FixedWidth, Text};
        for tab in SettingsTab::ALL {
            let mut s = clicks::state();
            two_panels(&mut s);
            s.settings_tab = tab;
            s.cfg.wrist_menu.offset_m = [-0.0253, 0.0117, 0.0921];
            s.cfg.wrist_menu.rotation_deg = [12.4, -30.6, 0.3];
            let before = format!("{:#?}", s.cfg);
            let mut own = Own::new(SurfaceId::Settings, settings::settings, Text::shared(FixedWidth));
            for i in 0..3 {
                own.build(&mut s, (1600, 1900), 1.0, true, vec![], &[], f64::from(i));
            }
            assert_eq!(format!("{:#?}", s.cfg), before, "{tab:?}");
            assert!(!s.dirty, "{tab:?}");
        }
    }

    #[test]
    fn notifications() {
        its_buttons_work(SettingsTab::Notifications, (1600, 1000), |s| (0..12).for_each(|_| s.journal.test_notification()));
    }

    #[test]
    fn about() {
        its_buttons_work(SettingsTab::About, (1600, 1600), |_| {});
    }
}
