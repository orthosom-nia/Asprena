use asprena_core::config::{AppearanceConfig, PanelAnimation, TextSize};
use asprena_core::theme::{Accent, Theme, ThemeMode};
use asprena_gui::{button, color_choice, cut_label, fold, label, Answer, Corners, Part, React, Shape, Stroke, Style, Xy};

use super::texts;
use crate::state::{AppState, UiAction};
use crate::ui::own::color;
use crate::ui::parts::{self, combo, details, hint, moved, section, setting_toggle, slider_f32};

/// Asprena's own accents: the crimson of the app icon first, then once round the colour
/// wheel. Each is strong enough to keep its hue on the dark ground and in the faint tints
/// (a pale one turns into another colour there). With the key of its name.
pub const ACCENTS: [(Accent, &str); 8] = [
    (Accent::new(255, 92, 116), "appearance.accent_crimson"),
    (Accent::new(255, 159, 67), "appearance.accent_amber"),
    (Accent::new(155, 216, 78), "appearance.accent_bamboo"),
    (Accent::new(47, 209, 168), "appearance.accent_jade"),
    (Accent::new(76, 195, 255), "appearance.accent_sky"),
    (Accent::new(111, 125, 255), "appearance.accent_lapis"),
    (Accent::new(176, 124, 255), "appearance.accent_violet"),
    (Accent::new(255, 106, 213), "appearance.accent_peony"),
];

pub fn appearance(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let (t, usual) = (texts(state), AppearanceConfig::default());
    let mut changed = false;
    section(p, theme, t("appearance.theme"), |p| {
        let modes = [
            (ThemeMode::Dark, t("appearance.theme_dark")),
            (ThemeMode::Light, t("appearance.theme_light")),
            (ThemeMode::System, t("appearance.theme_system")),
        ];
        let sizes = [(TextSize::Small, t("appearance.text_small")), (TextSize::Medium, t("appearance.text_medium")), (TextSize::Large, t("appearance.text_large"))];
        let c = &mut state.cfg.appearance;
        let mut colors = combo(p, theme, t("appearance.theme"), &mut c.theme, usual.theme, &modes);
        changed |= combo(p, theme, t("appearance.text_size"), &mut c.text_size, usual.text_size, &sizes);
        let chosen = (!c.dynamic_accent).then_some(c.accent);
        if let Some(accent) = accent(p, theme, c.accent, chosen, &t) {
            (c.accent, c.dynamic_accent) = (accent, false);
            colors = true;
        }
        if colors {
            state.refresh_theme();
            changed = true;
        }
    });
    section(p, theme, t("appearance.display"), |p| {
        let c = &mut state.cfg.appearance;
        changed |= slider_f32(p, theme, t("appearance.opacity"), &mut c.overall_opacity, usual.overall_opacity, 0.1..=1.0, "");
    });
    section(p, theme, t("appearance.wallpaper"), |p| {
        p.row(|p| {
            if button(p, t("app.browse")).clicked {
                state.push_action(UiAction::SetWallpaper);
            }
            if !state.cfg.appearance.wallpaper.is_empty() && button(p, t("app.reset")).clicked {
                state.push_action(UiAction::ClearWallpaper);
            }
            let path = &state.cfg.appearance.wallpaper;
            let path = if path.is_empty() { t("appearance.wallpaper_none") } else { path };
            cut_label(p, Style::size(12.0).color(parts::dim(theme, 0.93)).of(path));
        });
        hint(p, t("appearance.wallpaper_hint"), theme);
        if state.cfg.appearance.wallpaper.is_empty() {
            return;
        }
        fold(p, t("appearance.wallpaper_adjust"), |p| {
            let c = &mut state.cfg.appearance;
            changed |= slider_f32(p, theme, t("appearance.wallpaper_dim"), &mut c.wallpaper_dim, usual.wallpaper_dim, 0.0..=0.9, "");
            changed |= slider_f32(p, theme, t("appearance.wallpaper_zoom"), &mut c.wallpaper_zoom, usual.wallpaper_zoom, 1.0..=2.5, "×");
            // Which part shows when the picture is cropped (0.5 = centre).
            changed |= slider_f32(p, theme, t("appearance.wallpaper_x"), &mut c.wallpaper_x, usual.wallpaper_x, 0.0..=1.0, "");
            changed |= slider_f32(p, theme, t("appearance.wallpaper_y"), &mut c.wallpaper_y, usual.wallpaper_y, 0.0..=1.0, "");
        });
    });
    let c = &state.cfg.appearance;
    let is_changed = [
        c.dynamic_accent != usual.dynamic_accent,
        moved(c.render_scale, usual.render_scale),
        c.open_animation != usual.open_animation,
        moved(c.motion_speed, usual.motion_speed),
    ];
    details(p, theme, state.language, "appearance", &is_changed, |p| {
        if setting_toggle(p, theme, t("appearance.dynamic_accent"), "", &mut state.cfg.appearance.dynamic_accent, usual.dynamic_accent) {
            state.accent_polled = None;
            state.refresh_theme();
            changed = true;
        }
        let animations = [
            (PanelAnimation::FromWrist, t("appearance.anim_from_wrist")),
            (PanelAnimation::Fade, t("appearance.anim_fade")),
            (PanelAnimation::None, t("appearance.anim_none")),
        ];
        let c = &mut state.cfg.appearance;
        changed |= slider_f32(p, theme, t("appearance.render_scale"), &mut c.render_scale, usual.render_scale, 0.75..=2.0, "×");
        changed |= combo(p, theme, t("appearance.animation"), &mut c.open_animation, usual.open_animation, &animations);
        changed |= slider_f32(p, theme, t("appearance.motion_speed"), &mut c.motion_speed, usual.motion_speed, 0.25..=4.0, "×");
    });
    if changed {
        state.mark_dirty();
    }
}

/// Any colour, or one of a few. Returns the one that was picked.
fn accent(p: &mut Part, theme: &Theme, now: Accent, chosen: Option<Accent>, t: &impl Fn(&'static str) -> &'static str) -> Option<Accent> {
    p.row(|p| {
        label(p, Style::size(14.0).of(t("appearance.accent")));
        let mut c = color(now, 1.0);
        let changed = color_choice(p, &mut c).changed;
        let [r, g, b, _] = c.0;
        let mut picked = changed.then_some(Accent::new(r, g, b));
        for (preset, name) in ACCENTS {
            let tip = format!("{} {}", t(name), preset.to_hex());
            if swatch(p, theme, preset, chosen == Some(preset), &tip).clicked {
                picked = Some(preset);
            }
        }
        // Last in the row, so that nothing moves.
        let id = p.next_name().with("back");
        if now != Accent::default() && parts::back_button(p, theme, id, p.last()) {
            picked = Some(Accent::default());
        }
        picked
    })
}

/// One of the accents as the app shows it: the colour on its own faint tint (as on the
/// chosen tab), darkened like the theme darkens it on a light ground, and ringed when it is
/// the one in use. A plain square of the colour looked lighter than the colour in use, which
/// mostly appears as a tint: a pale orange read as yellow.
fn swatch(p: &mut Part, theme: &Theme, preset: Accent, chosen: bool, tip: &str) -> Answer {
    const SIZE: f32 = 26.0;
    let shown = if theme.dark { preset } else { preset.for_light() };
    let (rect, r) = p.widget(Xy::both(SIZE), React::Click);
    let round = Corners::all(SIZE * 0.3);
    p.paint(Shape::rect_filled(rect, round, parts::elevated(theme, 1.0)));
    p.paint(Shape::rect_filled(rect, round, color(shown, parts::CHOSEN)));
    p.paint(Shape::circle_filled(rect.middle(), SIZE * 0.26, color(shown, 1.0)));
    let edge = if chosen {
        Stroke::new(2.0, parts::text(theme, 0.95))
    } else if r.pointed {
        Stroke::new(1.5, color(shown, 0.9))
    } else {
        Stroke::new(1.0, color(shown, 0.45))
    };
    p.paint(Shape::rect_stroke(rect, round, edge));
    r.tip(p, tip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use asprena_core::config::Language;
    use asprena_core::i18n::tr;

    #[test]
    fn accents_are_named_and_start_with_the_default() {
        assert_eq!(ACCENTS[0].0, Accent::default());
        for (i, (accent, key)) in ACCENTS.iter().enumerate() {
            assert_ne!(tr(Language::En, key), *key, "{key}");
            assert_ne!(tr(Language::Ja, key), tr(Language::En, key), "{key}");
            assert!(ACCENTS[..i].iter().all(|(other, _)| other != accent), "{key} twice");
        }
    }
}
