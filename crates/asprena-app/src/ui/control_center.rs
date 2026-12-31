//! The window on the desktop: a header and the tabs of the settings.
use asprena_core::theme::Theme;
use asprena_gui::{button, label, xy, Color, Corners, Gui, Layer, Part, PushButton, Rect, Scroll, Shape, Stroke, Style, Xy};

use super::icons::{self, Icon};
use super::install;
use super::parts::{self, icon_button};
use super::tabs;
use crate::state::{AppState, SettingsTab, SurfaceId, UiAction, VrStatus};

pub fn control_center(g: &mut Gui, state: &mut AppState, _: SurfaceId) {
    let theme = &state.theme.clone();
    let (screen, scale) = (g.screen, g.pixels_per_point().max(0.5));
    let p = &mut g.part("control center", Layer::MAIN, screen);
    let ground = if theme.dark { Color::rgb(12, 10, 14) } else { Color::rgb(241, 239, 244) };
    p.paint(Shape::rect_filled(screen, Corners::SQUARE, ground));
    if install::screen(p, state, theme, screen) {
        return;
    }
    // Subtle glow behind the header only.
    let glow = Rect::new(screen.left_top(), xy(screen.width(), 64.0 * scale + 10.0));
    p.paint(Shape::rect_filled(glow, Corners::SQUARE, parts::accent(theme, 0.12)));
    // Keep content off the window edges.
    let inner = Rect::corners(screen.left_top() + xy(12.0, 6.0), screen.right_bottom() - xy(16.0, 12.0));

    let (top, body) = (inner.top + 64.0 * scale, inner.top + 64.0 * scale + 14.0);
    p.row_at(Rect::corners(inner.left_top(), xy(inner.right, top)), |p| header(p, state, theme, scale));
    let line = Stroke::new(1.0, parts::border(theme, 0.55));
    p.paint(Shape::segment(inner.left_top(), inner.right_top(), line));

    let left = Rect::corners(xy(inner.left, body), xy(inner.left + 212.0 * scale, inner.bottom));
    // Another one shows from the next frame on: a number that was typed here is still taken.
    let tab = state.settings_tab;
    p.at(left, |p| sidebar(p, state, theme));
    p.at(Rect::corners(xy(left.right + 16.0, body), inner.right_bottom()), |p| {
        let mut area = Scroll::vertical().shrink([false, false]).over();
        if parts::tab_changed(p.gui, "cc-content", tab, state.changelog_open) {
            area = area.offset(0.0);
        }
        p.scroll(area, "contents", |p| {
            tabs::contents(p, state, tab);
            p.space(48.0);
        });
    });
}

fn header(p: &mut Part, state: &mut AppState, theme: &Theme, scale: f32) {
    p.right();
    p.space(14.0);
    if button(p, Style::size(12.0).of(state.t("app.quit"))).clicked {
        state.push_action(UiAction::Quit);
    }
    p.space(4.0);
    for (icon, key, on, action) in [
        (Icon::Keyboard, "app.keyboard", state.keyboard_open, UiAction::ToggleKeyboard),
        (Icon::WristMenu, "app.wrist_menu", state.wrist_menu_open, UiAction::ToggleWristMenu),
        (Icon::Grid, "app.panels", state.deck_visible, UiAction::ToggleDeck),
    ] {
        if icon_button(p, theme, icon, 30.0, state.t(key), on).clicked {
            state.push_action(action);
        }
    }
    p.left();
    p.space(18.0 * scale);
    let logo = p.put(Xy::both(34.0 * scale));
    for s in icons::app(logo) {
        p.paint(s);
    }
    p.space(8.0);
    label(p, Style::size(24.0 * scale).color(parts::text(theme, 1.0)).of("Asprena"));
    p.space(18.0);
    status_chip(p, state, theme, scale);
}

fn status_chip(p: &mut Part, state: &AppState, theme: &Theme, scale: f32) {
    let (key, color) = match state.vr {
        VrStatus::Connected => ("status.connected", parts::success(theme, 1.0)),
        VrStatus::Waiting => ("app.steamvr_wait", parts::warning(theme, 1.0)),
        VrStatus::Mock | VrStatus::Disabled => ("app.mock_mode", parts::accent(theme, 1.0)),
        VrStatus::Error => ("status.disconnected", parts::danger(theme, 1.0)),
    };
    let laid = p.lay(Style::size(12.0 * scale).color(color).of(state.t(key)), f32::INFINITY);
    let r = p.put(xy(laid.size().x + 26.0 * scale, 24.0 * scale));
    p.paint(Shape::rect_filled(r, Corners::all(12.0 * scale), color.times(0.30)));
    p.paint(Shape::circle_filled(xy(r.left + 10.0 * scale, r.middle().y), 3.0, color));
    let pos = xy(r.left + 17.0 * scale, r.middle().y - laid.size().y * 0.5);
    p.paint(laid.at(pos));
}

fn sidebar(p: &mut Part, state: &mut AppState, theme: &Theme) {
    p.space(6.0);
    p.bottom();
    for (key, action) in [("app.open_plugins", UiAction::OpenPluginFolder), ("app.open_config", UiAction::OpenConfigFolder)] {
        let least = xy(p.width(), 30.0);
        if button(p, PushButton { least, ..PushButton::of(Style::size(12.0).of(state.t(key))) }).clicked {
            state.push_action(action);
        }
    }
    p.top();
    // Rows shrink so all tabs fit above the footer; only very short windows fall back to
    // scrolling.
    let row = (p.height() / SettingsTab::ALL.len() as f32 - p.gaps.gap.y).clamp(24.0, 38.0);
    p.scroll(Scroll::vertical().shrink([false, true]), "tabs", |p| tabs::list(p, state, theme, row));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::clicks;

    #[test]
    fn its_buttons_work() {
        // The second one is so low that the tabs scroll.
        for (w, h) in [(1280, 840), (900, 420)] {
            // All but the contents of the tabs.
            let places = (0..h / 7)
                .flat_map(|y| (0..w / 12).map(move |x| xy(x as f32 * 12.0 + 4.3, y as f32 * 7.0 + 3.3)))
                .filter(|p| p.x < 225.0 || p.y < 84.0);
            let done = |s: &mut AppState| {
                let tab = std::mem::replace(&mut s.settings_tab, SettingsTab::General);
                !std::mem::take(&mut s.actions).is_empty() || tab != SettingsTab::General
            };
            let clicks = clicks::count((SurfaceId::Desktop, control_center), (w, h), 1.0, clicks::state(), places, done);
            assert!(clicks > 400, "{clicks}");
        }
    }
}
