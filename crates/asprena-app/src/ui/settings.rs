//! The settings in VR: the tabs on the left, what the chosen one has on the right.
use asprena_core::theme::Theme;
use asprena_gui::{button, label, xy, Color, Corners, Gui, Layer, Part, PushButton, Rect, Scroll, Shape, Stroke, Style, Xy};

use super::icons::{self, Icon};
use super::install;
use super::parts::{self, icon_button};
use super::tabs;
use crate::state::{AppState, SurfaceId, UiAction};

pub fn settings(g: &mut Gui, state: &mut AppState, _: SurfaceId) {
    let theme = &state.theme.clone();
    let (screen, scale) = (g.screen, g.pixels_per_point().max(0.5));
    // A number field started editing: bring up the keyboard to type in it.
    if std::mem::take(&mut g.wants_typing) && !state.keyboard_open {
        state.push_action(UiAction::ToggleKeyboard);
    }
    let p = &mut g.part("settings", Layer::MAIN, screen);
    let card = screen.inset(4.0 * scale);
    let round = Corners::all(18.0);
    p.paint(Shape::rect_filled(card.shifted(xy(0.0, 8.0)), round, Color::black(90)));
    p.paint(Shape::rect_filled(card, round, parts::elevated(theme, 0.97)));
    p.paint(Shape::rect_stroke(card, round, Stroke::new(1.0, parts::border(theme, 0.85))));

    let p = &mut g.part("inside", Layer::MAIN, card.inset(12.0 * scale));
    let room = p.room();
    if install::screen(p, state, theme, room) {
        return;
    }
    header(p, state, theme, scale);
    p.space(6.0);
    let line = p.put(xy(p.width(), 1.0));
    p.paint(Shape::segment(line.left_middle(), line.right_middle(), Stroke::new(1.0, parts::border(theme, 0.65))));
    p.space(6.0);

    // Another one shows from the next frame on: a number that was typed here is still taken.
    let tab = state.settings_tab;
    let body = p.room();
    let left = Rect::new(body.left_top(), xy(196.0 * scale, body.height()));
    p.at(left, |p| {
        p.bottom();
        p.space(4.0);
        for (key, action) in [("app.reload", UiAction::ReloadConfig), ("app.open_config", UiAction::OpenConfigFolder)] {
            let words = Style::size(12.0).of(state.t(key));
            if button(p, PushButton { least: xy(left.width(), 30.0), ..PushButton::of(words) }).clicked {
                state.push_action(action);
            }
        }
        p.top();
        tabs::list(p, state, theme, 38.0);
    });
    let mut area = Scroll::vertical().shrink([false, false]).over();
    if parts::tab_changed(p.gui, "settings-content", tab, state.changelog_open) {
        area = area.offset(0.0);
    }
    let right = Rect::corners(xy(left.right + 18.0, body.top), body.right_bottom());
    p.at(right, |p| p.scroll(area, "contents", |p| tabs::contents(p, state, tab)));
}

fn header(p: &mut Part, state: &mut AppState, theme: &Theme, scale: f32) {
    p.row(|p| {
        p.right();
        if icon_button(p, theme, Icon::Close, 26.0 * scale, state.t("app.close"), false).clicked {
            state.push_action(UiAction::ToggleSettings);
        }
        if state.dirty {
            label(p, Style::size(12.0).color(parts::warning(theme, 1.0)).of(state.t("status.unsaved")));
        }
        p.left();
        let logo = p.put(Xy::both(26.0 * scale));
        for s in icons::app(logo) {
            p.paint(s);
        }
        label(p, Style::size(24.0).color(parts::text(theme, 1.0)).of("Asprena"));
        label(p, Style::size(13.0).color(parts::dim(theme, 0.93)).of(state.t("app.settings")));
    });
}

#[cfg(test)]
mod tests {
    use asprena_gui::text::FixedWidth;
    use asprena_gui::Text;

    use super::*;
    use crate::state::SettingsTab;
    use crate::ui::clicks;
    use crate::ui::own::Own;

    #[test]
    fn its_buttons_work() {
        // All but the contents of the tabs.
        let places = (0..142)
            .flat_map(|y| (0..133).map(move |x| xy(x as f32 * 12.0 + 4.3, y as f32 * 7.0 + 3.3)))
            .filter(|p| p.x < 215.0 || p.y < 60.0);
        let done = |s: &mut AppState| {
            let tab = std::mem::replace(&mut s.settings_tab, SettingsTab::General);
            !std::mem::take(&mut s.actions).is_empty() || tab != SettingsTab::General
        };
        let clicks = clicks::count((SurfaceId::Settings, settings), (1600, 1000), 1.0, clicks::state(), places, done);
        assert!(clicks > 800, "{clicks}");
    }

    /// Once, and not when it is there already.
    #[test]
    fn typing_a_number_brings_the_keyboard() {
        let typing = |g: &mut Gui, s: &mut AppState, id| {
            // Clicked once, however often the screen is built for it.
            if !std::mem::replace(&mut s.dirty, true) {
                g.wants_typing = true;
            }
            settings(g, s, id);
        };
        let mut own = Own::new(SurfaceId::Settings, typing, Text::shared(FixedWidth));
        let mut asked = |open, idle| {
            let mut s = clicks::state();
            (s.keyboard_open, s.dirty) = (open, idle);
            own.build(&mut s, (1600, 1000), 1.0, true, vec![], &[], 0.0);
            s.actions.len()
        };
        assert_eq!([asked(false, false), asked(false, true), asked(true, false)], [1, 0, 0]);
    }
}
