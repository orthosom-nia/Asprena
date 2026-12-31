use asprena_core::config::{KeyboardConfig, KEYBOARD_CURVE};
use asprena_core::pc_keyboard::{PcLayout, PcSize};
use asprena_core::theme::Theme;
use asprena_gui::{button, Part};

use super::texts;
use crate::state::{AppState, UiAction};
use crate::ui::parts::{combo, details, hint, moved, section, setting_toggle, slider_f32};

pub fn keyboard(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let (t, usual) = (texts(state), KeyboardConfig::default());
    section(p, theme, t("keyboard.title"), |p| {
        hint(p, t("keyboard.mode_pc_hint"), theme);
        let layouts = [(PcLayout::Auto, t("keyboard.pc_layout_auto")), (PcLayout::Jis, "JIS"), (PcLayout::Us, "US")];
        let sizes = [
            (PcSize::Compact, t("keyboard.pc_size_compact")),
            (PcSize::Standard, t("keyboard.pc_size_standard")),
            (PcSize::Full, t("keyboard.pc_size_full")),
        ];
        let c = &mut state.cfg.keyboard;
        let mut changed = combo(p, theme, t("keyboard.pc_layout"), &mut c.pc_layout, usual.pc_layout, &layouts);
        changed |= combo(p, theme, t("keyboard.pc_size"), &mut c.pc_size, usual.pc_size, &sizes);
        changed |= slider_f32(p, theme, t("keyboard.width"), &mut c.width_m, usual.width_m, 0.4..=2.0, " m");
        changed |= slider_f32(p, theme, t("keyboard.distance"), &mut c.distance_m, usual.distance_m, 0.25..=1.5, " m");
        changed |= setting_toggle(p, theme, t("keyboard.sound"), t("keyboard.key_sound_hint"), &mut c.keypress_sound, usual.keypress_sound);
        changed |= slider_f32(p, theme, t("keyboard.volume"), &mut c.sound_volume, usual.sound_volume, 0.0..=1.0, "");
        let test_sound = c.keypress_sound && button(p, t("keyboard.test_sound")).clicked;
        if changed {
            state.mark_dirty();
        }
        if test_sound {
            state.push_action(UiAction::TestSound);
        }
    });
    let c = &state.cfg.keyboard;
    let changed = [moved(c.curvature, usual.curvature), moved(c.opacity, usual.opacity), c.key_vibration != usual.key_vibration];
    details(p, theme, state.language, "keyboard", &changed, |p| {
        let c = &mut state.cfg.keyboard;
        let mut changed = slider_f32(p, theme, t("keyboard.curvature"), &mut c.curvature, usual.curvature, 0.0..=KEYBOARD_CURVE, "");
        changed |= slider_f32(p, theme, t("keyboard.opacity"), &mut c.opacity, usual.opacity, 0.1..=1.0, "");
        changed |= setting_toggle(p, theme, t("keyboard.haptics"), "", &mut c.key_vibration, usual.key_vibration);
        if changed {
            state.mark_dirty();
        }
    });
}
