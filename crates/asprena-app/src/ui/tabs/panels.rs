use asprena_core::config::{CaptureSource, PanelConfig};
use asprena_core::theme::Theme;
use asprena_gui::{button, choice, field, fold, label, Field, Frame, Id, Padding, Part, Stroke, Style};

use super::{capture, texts};
use crate::state::{AppState, UiAction};
use crate::ui::icons::Icon;
use crate::ui::parts::{self, details, hint, moved, section, setting_toggle, slider_f32};

pub fn panels(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let t = texts(state);
    if state.cfg.panels.is_empty() {
        label(p, Style::USUAL.color(parts::dim(theme, 0.9)).of(t("panels.empty")));
    } else {
        if button(p, t("panels.recenter")).clicked {
            state.push_action(UiAction::Recenter);
        }
        chosen_panel(p, state, theme);
    }
    p.space(8.0);
    capture::add(p, state, theme);
    capture::all_panels(p, state, theme);
}

/// The panels, and the settings of the one that was chosen.
fn chosen_panel(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let t = texts(state);
    p.space(6.0);
    let mut select = None;
    for panel in &state.cfg.panels {
        let selected = state.selected_panel.as_ref() == Some(&panel.id);
        if row(p, theme, panel, selected, t("panels.edit")) {
            // A second press closes its settings again.
            select = Some((!selected).then(|| panel.id.clone()));
        }
        p.space(3.0);
    }
    if let Some(select) = select {
        state.selected_panel = select;
    }
    let Some(chosen) = state.selected_panel_index() else {
        hint(p, t("panels.select"), theme);
        return;
    };
    p.space(8.0);
    let title = state.cfg.panels[chosen].title.clone();
    let mut usual = PanelConfig::default();
    state.cfg.new_panel.apply(&mut usual);
    section(p, theme, &title, |p| {
        let mut changed = state.edit_panel(chosen, |panel| settings(p, theme, panel, &usual, &t));
        let panel = &mut state.cfg.panels[chosen];
        let mut remove = None;
        p.row(|p| {
            if button(p, t("panels.reset_transform")).clicked {
                let new = &state.cfg.new_panel;
                (panel.yaw_deg, panel.pitch_deg, panel.local_pose) = (0.0, 0.0, None);
                (panel.distance_m, panel.width_m) = (new.distance_m, new.width_m);
                changed = true;
            }
            if button(p, t("panels.remove")).clicked {
                remove = Some(panel.id.clone());
            }
        });
        if let Some(id) = remove {
            state.push_action(UiAction::RemovePanel(id));
        }
        if changed {
            state.mark_dirty();
        }
    });
    let c = &state.cfg.panels[chosen];
    let changed = [
        moved(c.yaw_deg, usual.yaw_deg),
        moved(c.pitch_deg, usual.pitch_deg),
        moved(c.sharpness, usual.sharpness),
        c.antialias != usual.antialias,
        c.show_bar != usual.show_bar,
        !c.crop.is_identity(),
    ];
    details(p, theme, state.language, "panel", &changed, |p| {
        if state.edit_panel(chosen, |panel| more_settings(p, theme, panel, &usual, &t)) {
            state.mark_dirty();
        }
    });
}

/// True when it was chosen.
fn row(p: &mut Part, theme: &Theme, panel: &PanelConfig, selected: bool, choose: &str) -> bool {
    let (fill, edge) =
        if selected { (parts::accent(theme, 0.24), parts::accent(theme, 0.65)) } else { (parts::bg(theme, 0.35), parts::border(theme, 0.55)) };
    let frame = Frame { fill, line: Some(Stroke::new(1.0, edge)), rounding: 8.0, padding: Padding::all(8.0), ..Default::default() };
    let in_row = |p: &mut Part| {
        p.right();
        let chosen = choice(p, selected, choose).clicked;
        if panel.locked {
            parts::label_icon(p, Icon::Lock, 14.0, parts::warning(theme, 1.0));
        }
        if panel.pinned {
            parts::label_icon(p, Icon::Pin, 14.0, parts::accent(theme, 1.0));
        }
        p.left();
        let icon = if matches!(panel.source, CaptureSource::Monitor { .. }) { Icon::Monitor } else { Icon::Window };
        parts::label_icon(p, icon, 18.0, parts::accent(theme, 0.8));
        p.stack(|p| {
            p.gaps.gap.y = 3.0;
            label(p, Style::size(13.0).color(parts::text(theme, 0.95)).of(&panel.title));
            label(p, Style::size(12.0).color(parts::dim(theme, 0.86)).of(&panel.source.short_label()));
        });
        chosen
    };
    p.boxed(&frame, |p| p.row(in_row))
}

/// True when something was changed.
fn settings(p: &mut Part, theme: &Theme, panel: &mut PanelConfig, usual: &PanelConfig, t: &impl Fn(&'static str) -> &'static str) -> bool {
    let mut changed = slider_f32(p, theme, t("panels.width"), &mut panel.width_m, usual.width_m, 0.4..=4.0, " m");
    // A panel moved by hand keeps its own place; touching this slider (and the angles) hands
    // placement back to them.
    if slider_f32(p, theme, t("panels.distance"), &mut panel.distance_m, usual.distance_m, 0.4..=5.0, " m") {
        panel.local_pose = None;
        changed = true;
    }
    changed |= slider_f32(p, theme, t("panels.curvature"), &mut panel.curvature, usual.curvature, 0.0..=asprena_core::config::PANEL_CURVE, "");
    changed |= slider_f32(p, theme, t("panels.opacity"), &mut panel.opacity, usual.opacity, 0.1..=1.0, "");
    changed |= slider_f32(p, theme, t("panels.brightness"), &mut panel.brightness, usual.brightness, 0.2..=1.5, "×");
    for (title, explain, value, usual) in [
        ("panels.visible", "", &mut panel.visible, usual.visible),
        ("panels.pinned", t("panels.pinned_hint"), &mut panel.pinned, usual.pinned),
        ("panels.locked", t("panels.locked_hint"), &mut panel.locked, usual.locked),
    ] {
        changed |= setting_toggle(p, theme, t(title), explain, value, usual);
    }
    changed
}

/// The seldom used ones. True when something was changed.
fn more_settings(p: &mut Part, theme: &Theme, panel: &mut PanelConfig, usual: &PanelConfig, t: &impl Fn(&'static str) -> &'static str) -> bool {
    let name = Some(Id::new(("panel title", &panel.id)));
    let mut changed = field(p, &mut panel.title, Field { name, ..Field::USUAL }).changed;
    let mut placed = slider_f32(p, theme, t("panels.yaw"), &mut panel.yaw_deg, usual.yaw_deg, -90.0..=90.0, "°");
    placed |= slider_f32(p, theme, t("panels.pitch"), &mut panel.pitch_deg, usual.pitch_deg, -45.0..=45.0, "°");
    if placed {
        panel.local_pose = None;
        changed = true;
    }
    changed |= slider_f32(p, theme, t("panels.sharpness"), &mut panel.sharpness, usual.sharpness, 0.0..=1.0, "");
    for (title, value, usual) in [
        ("panels.antialias", &mut panel.antialias, usual.antialias),
        ("panels.show_bar", &mut panel.show_bar, usual.show_bar),
    ] {
        changed |= setting_toggle(p, theme, t(title), "", value, usual);
    }
    p.space(4.0);
    fold(p, t("panels.crop"), |p| {
        let c = &mut panel.crop;
        for (title, value) in
            [("panels.crop_left", &mut c.left), ("panels.crop_top", &mut c.top), ("panels.crop_right", &mut c.right), ("panels.crop_bottom", &mut c.bottom)]
        {
            changed |= slider_f32(p, theme, t(title), value, 0.0, 0.0..=0.45, "");
        }
    });
    changed
}
