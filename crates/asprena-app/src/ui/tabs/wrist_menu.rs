use asprena_core::config::{MediaVisibility, WristMenuAnchor, WristMenuConfig, WristMenuStyle};
use asprena_core::theme::Theme;
use asprena_gui::{button, Part};

use super::texts;
use crate::state::AppState;
use crate::ui::parts::{combo, details, hint, moved, plain_toggle, section, setting_toggle, slider_f32};

pub fn wrist_menu(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let (t, usual) = (texts(state), WristMenuConfig::default());
    let mut changed = false;
    section(p, theme, t("wrist_menu.title"), |p| {
        let anchors = [
            (WristMenuAnchor::LeftHand, t("wrist_menu.anchor_left")),
            (WristMenuAnchor::RightHand, t("wrist_menu.anchor_right")),
        ];
        let styles = [
            (WristMenuStyle::Bar, t("wrist_menu.style_bar")),
            (WristMenuStyle::Tall, t("wrist_menu.style_tall")),
            (WristMenuStyle::TallNarrow, t("wrist_menu.style_tall_narrow")),
        ];
        let media = [
            (MediaVisibility::WhenPlaying, t("wrist_menu.media_when_playing")),
            (MediaVisibility::Always, t("wrist_menu.media_always")),
            (MediaVisibility::Never, t("wrist_menu.media_never")),
        ];
        let c = &mut state.cfg.wrist_menu;
        changed |= setting_toggle(p, theme, t("wrist_menu.enabled"), "", &mut c.enabled, usual.enabled);
        changed |= combo(p, theme, t("wrist_menu.anchor"), &mut c.anchor, usual.anchor, &anchors);
        changed |= combo(p, theme, t("wrist_menu.style"), &mut c.style, usual.style, &styles);
        // Not saved: a mode for placing it by hand.
        plain_toggle(p, theme, t("wrist_menu.edit"), t("wrist_menu.edit_hint"), &mut state.wrist_menu_edit);
        changed |= combo(p, theme, t("wrist_menu.media"), &mut c.show_media, usual.show_media, &media);
    });
    let (at, turned) = state.usual_wrist_place();
    let c = &state.cfg.wrist_menu;
    let is_place = |i: usize| [moved(c.offset_m[i], at[i]), moved(c.rotation_deg[i], turned[i])].map(|m| m && !c.auto_place);
    let is_changed = [
        moved(c.width_m, usual.width_m),
        moved(c.opacity, usual.opacity),
        c.always_show_dock != usual.always_show_dock,
        c.show_notifications != usual.show_notifications,
        c.clock_24h != usual.clock_24h,
        c.show_seconds != usual.show_seconds,
        c.show_date != usual.show_date,
        c.show_battery != usual.show_battery,
    ];
    let is_changed: Vec<bool> = is_changed.into_iter().chain((0..3).flat_map(is_place)).collect();
    details(p, theme, state.language, "wrist_menu", &is_changed, |p| {
        let c = &mut state.cfg.wrist_menu;
        changed |= slider_f32(p, theme, t("wrist_menu.width"), &mut c.width_m, usual.width_m, 0.15..=0.8, " m");
        changed |= slider_f32(p, theme, t("wrist_menu.opacity"), &mut c.opacity, usual.opacity, 0.1..=1.0, "");
        hint(p, t("wrist_menu.place_hint"), theme);
        // Position on the hand, in cm relative to the controller.
        let mut cm = c.offset_m.map(|m| m * 100.0);
        let mut placed = false;
        for (value, key, range) in [
            (0, "wrist_menu.pos_side", -12.0..=12.0),
            (1, "wrist_menu.pos_up", -12.0..=12.0),
            (2, "wrist_menu.pos_back", -5.0..=25.0),
        ] {
            placed |= slider_f32(p, theme, t(key), &mut cm[value], at[value] * 100.0, range, " cm");
        }
        if placed {
            c.offset_m = cm.map(|cm| cm / 100.0);
        }
        // Rotation on the hand: tilt (X), turn (Y), roll (Z).
        for (i, key) in ["wrist_menu.tilt", "wrist_menu.turn", "wrist_menu.roll"].into_iter().enumerate() {
            placed |= slider_f32(p, theme, t(key), &mut c.rotation_deg[i], turned[i], -180.0..=180.0, "°");
        }
        if button(p, t("wrist_menu.pos_reset")).clicked {
            c.auto_place = true;
            changed = true;
        } else if placed {
            // All put back one by one: as if it had never been moved.
            let away = |now: [f32; 3], usual: [f32; 3]| now.iter().zip(usual).any(|(now, usual)| moved(*now, usual));
            c.auto_place = !away(cm, at.map(|m| m * 100.0)) && !away(c.rotation_deg, turned);
            changed = true;
        }
        changed |= setting_toggle(p, theme, t("wrist_menu.dock"), "", &mut c.always_show_dock, usual.always_show_dock);
        for (key, value, usual) in [
            ("wrist_menu.notifications", &mut c.show_notifications, usual.show_notifications),
            ("wrist_menu.clock_24h", &mut c.clock_24h, usual.clock_24h),
            ("wrist_menu.show_seconds", &mut c.show_seconds, usual.show_seconds),
            ("wrist_menu.show_date", &mut c.show_date, usual.show_date),
            ("wrist_menu.show_battery", &mut c.show_battery, usual.show_battery),
        ] {
            changed |= setting_toggle(p, theme, t(key), "", value, usual);
        }
    });
    if changed {
        state.place_wrist_menu();
        state.mark_dirty();
    }
}
