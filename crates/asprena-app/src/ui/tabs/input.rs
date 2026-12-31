use asprena_core::config::InputConfig;
use asprena_core::theme::Theme;
use asprena_gui::{button, field, label, separator, table, xy, Field, Id, Part, Style};

use super::texts;
use crate::state::{AppState, BindingRow, UiAction};
use crate::ui::parts::{self, details, hint, moved, section, setting_toggle, slider_f32};

pub fn input(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let (t, usual) = (texts(state), InputConfig::default());
    let mut changed = false;
    section(p, theme, t("input.title"), |p| {
        let c = &mut state.cfg.input;
        changed |= slider_f32(p, theme, t("input.scroll_speed"), &mut c.scroll_speed, usual.scroll_speed, 0.1..=4.0, "×");
        changed |= setting_toggle(p, theme, t("input.scroll_invert"), "", &mut c.scroll_invert, usual.scroll_invert);
        changed |= slider_f32(p, theme, t("input.haptics"), &mut c.vibration_strength, usual.vibration_strength, 0.0..=1.0, "");
        if button(p, t("input.test_haptics")).clicked {
            state.push_action(UiAction::TestHaptics);
        }
    });
    section(p, theme, t("input.game"), |p| {
        let on = &mut state.cfg.input.keep_from_game;
        changed |= setting_toggle(p, theme, t("input.keep_from_game"), t("input.keep_from_game_hint"), on, usual.keep_from_game);
        if *on {
            hint(p, t("input.steamvr_setting"), theme);
            if state.steamvr_keeps_from_game == Some(false) {
                label(p, Style::size(13.0).color(parts::warning(theme, 1.0)).of(t("input.steamvr_setting_off")));
            }
        }
    });
    section(p, theme, t("input.controls_table"), |p| {
        let head = [t("input.action"), t("input.binding")].map(Into::into);
        let rows = [
            ("input.action_click", "input.bind_trigger"),
            ("input.action_middle", "input.bind_b_touch"),
            ("input.action_scroll", "input.bind_stick"),
            ("input.action_grab", "input.bind_grip"),
        ]
        .map(|(action, buttons)| [t(action).into(), Style::USUAL.color(parts::dim(theme, 0.93)).of(t(buttons))]);
        let all: Vec<_> = std::iter::once(head).chain(rows).collect();
        table(p, xy(20.0, 10.0), true, &all);
    });
    let c = &state.cfg.input;
    let (g, u) = (&c.gestures, &usual.gestures);
    let is_changed = [
        c.summon_to_view != usual.summon_to_view,
        moved(c.lying_angle_deg, usual.lying_angle_deg),
        moved(c.pointer_smoothing, usual.pointer_smoothing),
        g.double_tap_toggle_all != u.double_tap_toggle_all,
        g.x_stick_keyboard != u.x_stick_keyboard,
        g.held_stick_distance != u.held_stick_distance,
        g.held_stick_size != u.held_stick_size,
        g.grip_twice_to_hold != u.grip_twice_to_hold,
        g.other_hand_pin != u.other_hand_pin,
        g.other_hand_lock != u.other_hand_lock,
        g.other_hand_delete != u.other_hand_delete,
        g.touch_right_click != u.touch_right_click,
    ];
    details(p, theme, state.language, "input", &is_changed, |p| {
        // The head's pitch now, to pick the angle while lying down.
        let pitch = if state.hmd_valid { state.hmd_pose.forward().y.clamp(-1.0, 1.0).asin().to_degrees().abs() } else { 0.0 };
        let c = &mut state.cfg.input;
        changed |= setting_toggle(p, theme, t("input.summon_to_view"), t("input.summon_to_view_hint"), &mut c.summon_to_view, usual.summon_to_view);
        changed |= slider_f32(p, theme, t("input.lying_angle"), &mut c.lying_angle_deg, usual.lying_angle_deg, 30.0..=85.0, "°");
        hint(p, &t("input.lying_angle_hint").replace("{deg}", &format!("{pitch:.0}")), theme);
        changed |= slider_f32(p, theme, t("input.smoothing"), &mut c.pointer_smoothing, usual.pointer_smoothing, 0.0..=1.0, "");
        p.space(6.0);
        label(p, Style::size(14.0).color(parts::accent(theme, 1.0)).of(t("input.shortcuts")));
        let c = &mut c.gestures;
        for (key, value, usual) in [
            ("input.shortcut_toggle_all", &mut c.double_tap_toggle_all, u.double_tap_toggle_all),
            ("input.shortcut_keyboard", &mut c.x_stick_keyboard, u.x_stick_keyboard),
            ("input.shortcut_grab_distance", &mut c.held_stick_distance, u.held_stick_distance),
            ("input.shortcut_grab_resize", &mut c.held_stick_size, u.held_stick_size),
            ("input.shortcut_double_grip", &mut c.grip_twice_to_hold, u.grip_twice_to_hold),
            ("input.gesture_other_hand_pin", &mut c.other_hand_pin, u.other_hand_pin),
            ("input.gesture_other_hand_lock", &mut c.other_hand_lock, u.other_hand_lock),
            ("input.gesture_other_hand_delete", &mut c.other_hand_delete, u.other_hand_delete),
            ("input.shortcut_right_click", &mut c.touch_right_click, u.touch_right_click),
        ] {
            changed |= setting_toggle(p, theme, t(key), "", value, usual);
        }
        p.space(6.0);
        label(p, Style::size(14.0).color(parts::accent(theme, 1.0)).of(t("input.plugin_bindings")));
        bindings(p, state, theme);
    });
    if changed {
        state.mark_dirty();
    }
}

/// The buttons that plugins asked for, and what they are set to.
fn bindings(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let t = texts(state);
    hint(p, t("input.plugin_bindings_hint"), theme);
    if state.binding_rows.is_empty() {
        label(p, Style::USUAL.color(parts::dim(theme, 0.82)).of(t("input.no_plugin_actions")));
        return;
    }
    for row in state.binding_rows.clone() {
        separator(p);
        about(p, &row, &t, theme);
        let so_far = state.binding_recording.as_ref().filter(|(key, _)| *key == row.key).map(|(_, so_far)| so_far.clone());
        match so_far {
            Some(so_far) => {
                p.lines(|p| {
                    label(p, Style::USUAL.color(parts::warning(theme, 1.0)).of(t("input.binding_recording")));
                    label(p, Style::MONO.of(&so_far));
                    if button(p, t("input.binding_cancel")).clicked {
                        state.push_action(UiAction::BindingCancel);
                    }
                });
            }
            None => edit(p, state, row, &t),
        }
    }
    separator(p);
    hint(p, t("input.binding_format_hint"), theme);
}

fn about(p: &mut Part, row: &BindingRow, t: &impl Fn(&'static str) -> &'static str, theme: &Theme) {
    p.lines(|p| {
        label(p, Style::STRONG.of(&format!("{} — {}", row.plugin, row.action)));
        label(p, Style::MONO.of(row.binding.as_deref().unwrap_or(t("input.binding_none"))));
        if row.is_default && row.binding.is_some() {
            label(p, Style::USUAL.color(parts::dim(theme, 0.82)).of(t("input.binding_default")));
        }
    });
    if row.shared_with_game {
        label(p, Style::USUAL.color(parts::warning(theme, 1.0)).of(t("input.binding_game_warning")));
    }
    if row.default_refused {
        hint(p, t("input.binding_default_refused"), theme);
    }
    if let Some(error) = &row.error {
        let text = match error.as_str() {
            "unreadable" => t("input.binding_unreadable").to_string(),
            "reserved" => t("input.binding_reserved").to_string(),
            "save_failed" => t("input.binding_save_failed").to_string(),
            other => t("input.binding_taken").replace("{action}", other.strip_prefix("taken:").unwrap_or(other)),
        };
        label(p, Style::USUAL.color(parts::danger(theme, 1.0)).of(&text));
    }
}

fn edit(p: &mut Part, state: &mut AppState, row: BindingRow, t: &impl Fn(&'static str) -> &'static str) {
    p.lines(|p| {
        if button(p, t("input.binding_record")).clicked {
            state.push_action(UiAction::BindingRecord(row.key.clone()));
        }
        if row.binding.is_some() && button(p, t("input.binding_unbind")).clicked {
            state.push_action(UiAction::BindingUnbind(row.key.clone()));
        }
        if !row.is_default && button(p, t("input.binding_reset")).clicked {
            state.push_action(UiAction::BindingReset(row.key.clone()));
        }
    });
    // The numbers (times) and anything else, as text.
    p.row(|p| {
        let draft = state.binding_drafts.get(&row.key).cloned();
        let mut edited = draft.is_some();
        let mut text = draft.or(row.binding).unwrap_or_default();
        let name = Some(Id::new(("binding", &row.key)));
        if field(p, &mut text, Field { name, mono: true, width: 360.0, ..Field::USUAL }).changed {
            state.binding_drafts.insert(row.key.clone(), text.clone());
            edited = true;
        }
        if p.only_if(edited, |p| button(p, t("input.binding_apply"))).clicked {
            state.push_action(UiAction::BindingSet(row.key, text));
        }
    });
}
