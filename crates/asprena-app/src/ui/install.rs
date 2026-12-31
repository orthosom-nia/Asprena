//! "Asprena is not installed" above the settings, and the install screen, which
//! takes the whole window (install.rs does the work). Shown in the desktop window and in VR alike;
//! the UAC prompt itself appears on the PC screen.
//!
//! Two places stay after the notice was put away: the About tab installs,
//! and admin mode (General tab) says why it cannot be used.
use asprena_core::theme::Theme;
use asprena_gui::{button, label, xy, Part, PushButton, Rect, Scroll, Shape, Stroke, Style};

use super::icons;
use super::parts::{self, card, hint, plain_toggle};
use crate::state::{AppState, SettingsTab, UiAction, UpdateUi};

/// At the top of every settings tab: the notice for a copy that is not installed, and that a
/// new version is out.
pub fn notice(p: &mut Part, state: &mut AppState, theme: &Theme) {
    if state.install.offer && !state.cfg.install_notice_closed {
        banner(p, state, theme);
    }
    if crate::update::enabled() {
        update_banner(p, state, theme);
    }
}

fn update_banner(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let (words, version) = match &state.update {
        UpdateUi::Found(v) => ("update.found", v.clone()),
        UpdateUi::Ready(v) => ("update.ready", v.clone()),
        _ => return,
    };
    if state.update_later.as_ref() == Some(&version) {
        return;
    }
    card(p, theme, |p| {
        label(p, Style::size(14.0).color(parts::warning(theme, 1.0)).of(state.t("install.ask_update")));
        p.space(2.0);
        hint(p, &state.t(words).replace("{}", &version), theme);
        p.space(4.0);
        p.row(|p| {
            if button(p, state.t("update.install")).clicked {
                state.push_action(UiAction::InstallUpdate);
                // How it goes is shown there.
                state.settings_tab = SettingsTab::About;
                state.changelog_open = false;
            }
            if button(p, state.t("install.later")).clicked {
                state.update_later = Some(version);
            }
        });
    });
    p.space(8.0);
}

fn banner(p: &mut Part, state: &mut AppState, theme: &Theme) {
    card(p, theme, |p| {
        label(p, Style::size(14.0).color(parts::warning(theme, 1.0)).of(state.t("install.banner_title")));
        p.space(2.0);
        hint(p, state.t("install.banner"), theme);
        p.space(4.0);
        p.row(|p| {
            open_button(p, state);
            if button(p, state.t("install.never")).clicked {
                state.push_action(UiAction::CloseInstallNotice);
            }
        });
    });
    p.space(8.0);
}

/// On the About tab, for a copy that is not installed: that it is not, and the
/// button to install it.
pub fn standing(p: &mut Part, state: &mut AppState, theme: &Theme) {
    if state.install.admin_allowed {
        return;
    }
    p.space(4.0);
    label(p, Style::size(12.0).color(parts::warning(theme, 1.0)).of(state.t("install.not_installed")));
    open_button(p, state);
    p.space(4.0);
}

/// Under the admin mode switch of a copy that may not use it: why, and the
/// button to install it.
pub fn admin_needs_install(p: &mut Part, state: &mut AppState, theme: &Theme) {
    label(p, Style::size(13.0).color(parts::warning(theme, 1.0)).of(state.t("general.run_as_admin_needs_install")));
    open_button(p, state);
}

/// Opens the install screen.
fn open_button(p: &mut Part, state: &mut AppState) {
    if button(p, state.t("install.start")).clicked {
        state.push_action(UiAction::OpenInstall);
    }
}

/// Room for the scroll bar.
const BAR: f32 = 18.0;

/// The install screen, while it is open: takes all of `room` (the desktop window, or the
/// settings in VR), so nothing else can be pressed meanwhile. False: it is not open.
pub fn screen(p: &mut Part, state: &mut AppState, theme: &Theme, room: Rect) -> bool {
    let Some(admin) = state.install.page else { return false };
    let done = state.install.done;
    let half = (room.width() - 48.0).min(760.0) / 2.0;
    let middle = room.middle().x;
    let column = Rect::corners(xy(middle - half, room.top + 28.0), xy(middle + half, room.bottom - 24.0));
    // As wide as the page beside its scroll bar.
    let buttons = Rect::corners(xy(column.left, column.bottom - 40.0), column.right_bottom() - xy(BAR, 0.0));
    let body = Rect::corners(column.left_top(), xy(column.right, buttons.top - 16.0));
    let mut on = admin;
    let busy = state.install.busy;
    p.at(body, |p| p.scroll(Scroll::vertical().shrink([false, false]), "install", |p| if done { finished(p, state, theme) } else { page(p, state, theme, &mut on) }));
    if on != admin {
        state.install.page = Some(on);
    }
    let edge = Stroke::new(1.0, parts::border(theme, 0.6));
    p.paint(Shape::segment(buttons.left_top() - xy(0.0, 8.0), buttons.right_top() - xy(0.0, 8.0), edge));
    p.row_at(buttons, |p| {
        p.right();
        let least = xy(120.0, 36.0);
        let main = |words| PushButton { least, fill: Some(parts::accent(theme, 0.34)), ..PushButton::of(words) };
        if done {
            if button(p, main(state.t("install.restart"))).clicked {
                state.push_action(UiAction::RestartInstalled);
            }
            // Also a way out without restarting (and if the restart
            // fails, this screen is not a dead end).
            if button(p, PushButton { least, ..PushButton::of(state.t("app.close")) }).clicked {
                state.push_action(UiAction::CloseInstall);
            }
            return;
        }
        if p.only_if(!busy, |p| button(p, main(state.t("install.start"))).clicked) {
            state.push_action(UiAction::Install(on));
        }
        if p.only_if(!busy, |p| button(p, PushButton { least, ..PushButton::of(state.t("install.cancel")) }).clicked) {
            state.push_action(UiAction::CloseInstall);
        }
    });
    true
}

fn heading(p: &mut Part, theme: &Theme, title: &str) {
    p.row(|p| {
        for s in icons::app(p.put(xy(44.0, 44.0))) {
            p.paint(s);
        }
        label(p, Style::size(24.0).color(parts::text(theme, 1.0)).of(title));
    });
    p.space(12.0);
}

fn failure(p: &mut Part, theme: &Theme, line: Option<String>) {
    if let Some(line) = line {
        p.space(10.0);
        label(p, Style::size(14.0).color(parts::danger(theme, 1.0)).of(&line));
    }
}

/// Installed; this copy runs on until the button is pressed.
fn finished(p: &mut Part, state: &mut AppState, theme: &Theme) {
    p.set_width(p.width() - BAR);
    heading(p, theme, state.t("install.done_title"));
    label(p, Style::size(14.0).color(parts::text(theme, 0.92)).of(state.t("install.done")));
    p.space(14.0);
    card(p, theme, |p| {
        for (key, value) in [("install.place", state.install.dir.as_str()), ("install.versions", env!("CARGO_PKG_VERSION"))] {
            label(p, Style::size(14.0).color(parts::text(theme, 0.95)).of(&format!("{}: {value}", state.t(key))));
        }
    });
    failure(p, theme, state.install.error.clone());
}

fn page(p: &mut Part, state: &mut AppState, theme: &Theme, on: &mut bool) {
    p.set_width(p.width() - BAR);
    heading(p, theme, state.t("install.title"));
    label(p, Style::size(14.0).color(parts::text(theme, 0.92)).of(state.t("install.kept")));
    p.space(14.0);
    card(p, theme, |p| {
        let place = format!("{}: {}", state.t("install.place"), state.install.dir);
        label(p, Style::size(14.0).color(parts::text(theme, 0.95)).of(&place));
        p.space(6.0);
        p.only_if(!state.install.busy, |p| plain_toggle(p, theme, state.t("install.with_admin"), state.t("install.with_admin_hint"), on));
        if !state.install.plugins.is_empty() {
            p.space(6.0);
            label(p, Style::size(13.0).color(parts::dim(theme, 1.0)).of(state.t("install.plugins")));
        }
        for i in 0..state.install.plugins.len() {
            let (_, name, mut add) = state.install.plugins[i];
            if p.only_if(!state.install.busy, |p| plain_toggle(p, theme, state.t(name), "", &mut add)) {
                state.install.plugins[i].2 = add;
            }
        }
        if state.install.local_plugins {
            p.space(6.0);
            label(p, Style::size(13.0).color(parts::warning(theme, 1.0)).of(state.t("install.local_plugins")));
        }
    });
    if state.install.busy {
        p.space(10.0);
        label(p, Style::size(16.0).color(parts::accent(theme, 1.0)).of(state.t("install.waiting")));
    }
    failure(p, theme, state.install.error.as_ref().map(|e| format!("{}: {e}", state.t("install.failed"))));
}
