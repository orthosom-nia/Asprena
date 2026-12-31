use asprena_core::config::{Language, PluginsConfig};
use asprena_core::plugin::{PluginRuntime, PluginSettingKind, PluginSettingSpec, PluginSettingValue};
use asprena_core::theme::Theme;
use asprena_gui::{
    button, check, choice, color_choice, field, fold, label, list, number, slider, Color, Field, Frame, Id, Number, Padding, Part, PushButton, Slider, Stroke, Style,
};

use super::texts;
use crate::state::{AppState, PluginView, UiAction};
use crate::ui::icons::Icon;
use crate::ui::parts::{self, hint, section, setting_toggle, switch};

pub fn plugins(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let (t, usual) = (texts(state), PluginsConfig::default());
    section(p, theme, t("plugins.title"), |p| {
        let c = &mut state.cfg.plugins;
        if setting_toggle(p, theme, t("plugins.enabled"), t("plugins.enabled_hint"), &mut c.enabled, usual.enabled) {
            state.mark_dirty();
            state.push_action(UiAction::ReloadPlugins);
        }
        p.row(|p| {
            if button(p, t("plugins.folder")).clicked {
                state.push_action(UiAction::OpenPluginFolder);
            }
            if button(p, t("plugins.reload")).clicked {
                state.push_action(UiAction::ReloadPlugins);
            }
        });
    });
    if state.plugins.is_empty() {
        section(p, theme, t("plugins.none"), |p| hint(p, t("plugins.none_hint"), theme));
        return;
    }
    // While all are switched off they stay in view, greyed.
    p.only_if(state.cfg.plugins.enabled, |p| installed(p, state, theme, &t));
}

fn installed(p: &mut Part, state: &mut AppState, theme: &Theme, t: &impl Fn(&'static str) -> &'static str) {
    let mut actions = Vec::new();
    // Another one shows from the next frame on: a number that was typed here is still taken.
    let shown = state.plugin_selected.and_then(|i| state.plugins.get(i));
    let mut chosen = state.plugin_selected;
    for (i, plugin) in state.plugins.iter().enumerate() {
        let selected = state.plugin_selected == Some(i);
        // A press on one never becomes one on another that takes its place.
        let name = Id::new(("plugin row", &plugin.manifest.id));
        if p.named(name, |p| row(p, theme, plugin, selected, t, &mut actions)) {
            chosen = (!selected).then_some(i);
        }
        p.space(3.0);
    }
    if let Some(plugin) = shown {
        let name = Id::new(("plugin details", &plugin.manifest.id));
        p.named(name, |p| section(p, theme, &plugin.manifest.name, |p| details(p, theme, plugin, state.language, t, &mut actions)));
    }
    state.plugin_selected = chosen;
    for a in actions {
        state.push_action(a);
    }
}

/// True when its details are to show or hide.
fn row(p: &mut Part, theme: &Theme, plugin: &PluginView, selected: bool, t: &impl Fn(&'static str) -> &'static str, actions: &mut Vec<UiAction>) -> bool {
    let (fill, edge) =
        if selected { (parts::accent(theme, 0.24), parts::accent(theme, 0.60)) } else { (parts::bg(theme, 0.35), parts::border(theme, 0.55)) };
    let frame = Frame { fill, line: Some(Stroke::new(1.0, edge)), rounding: 8.0, padding: Padding::all(8.0), ..Default::default() };
    let m = &plugin.manifest;
    let nested = plugin.parent.is_some();
    let in_row = |p: &mut Part| {
        p.right();
        let mut on = plugin.enabled;
        let r = switch(p, &mut on, theme);
        r.answer.tip(p, t("plugins.enable"));
        if r.changed {
            actions.push(UiAction::SetPluginEnabled(m.id.clone(), on));
        }
        p.space(6.0);
        let clicked = choice(p, selected, t("plugins.details")).clicked;
        p.space(6.0);
        let (key, color) = condition(plugin, theme);
        label(p, Style::size(13.0).color(color).of(t(key)));
        p.left();
        parts::label_icon(p, Icon::Plug, if nested { 15.0 } else { 18.0 }, parts::accent(theme, if nested { 0.6 } else { 0.8 }));
        p.stack(|p| {
            p.gaps.gap.y = 3.0;
            label(p, Style::size(13.0).color(parts::text(theme, 0.95)).of(&m.name));
            let about = format!("{} · v{} · {}", m.id, m.version, plugin.runtime_label());
            label(p, Style::size(12.0).color(parts::dim(theme, 0.86)).of(&about));
        });
        clicked
    };
    // A hosted plugin sits indented under the plugin that runs it.
    p.indented(if nested { 24.0 } else { 0.0 }, |p| p.boxed(&frame, |p| p.row(in_row)))
}

fn condition(plugin: &PluginView, theme: &Theme) -> (&'static str, Color) {
    let (warning, dim) = (parts::warning(theme, 1.0), parts::dim(theme, 0.82));
    match (plugin.unapproved, plugin.admin) {
        (Some(true), true) => ("plugins.state_changed", warning),
        (Some(false), true) => ("plugins.state_unapproved", warning),
        (Some(true), false) => ("plugins.state_changed_user", warning),
        (Some(false), false) => ("plugins.state_not_allowed", warning),
        _ if !plugin.enabled => ("plugins.state_disabled", dim),
        _ if plugin.error.is_some() => ("plugins.state_error", parts::danger(theme, 1.0)),
        _ if plugin.running => ("plugins.state_running", parts::success(theme, 1.0)),
        _ => ("plugins.state_stopped", warning),
    }
}

fn details(p: &mut Part, theme: &Theme, plugin: &PluginView, language: Language, t: &impl Fn(&'static str) -> &'static str, actions: &mut Vec<UiAction>) {
    let m = &plugin.manifest;
    label(p, Style::size(12.0).color(parts::dim(theme, 0.93)).of(&m.description));
    let runtime = match m.runtime {
        PluginRuntime::Process => "plugins.runtime_process",
        PluginRuntime::Dll => "plugins.runtime_dll",
    };
    label(p, Style::size(12.0).color(parts::dim(theme, 0.78)).of(&format!("{}: {}", t("plugins.runtime"), t(runtime))));
    if let Some(error) = &plugin.error {
        label(p, Style::USUAL.color(parts::danger(theme, 1.0)).of(error));
    }

    let mut may = Vec::new();
    if plugin.input_send {
        may.push("plugins.perm_input_send");
    }
    if plugin.layout {
        may.push("plugins.perm_layout");
    }
    let ask_for = |p: &mut Part, may: &[&'static str]| {
        label(p, Style::size(12.0).of(t("plugins.permissions")));
        for key in may {
            label(p, Style::size(12.0).color(parts::text(theme, 0.9)).of(&format!("・{}", t(key))));
        }
    };
    if let Some(changed) = plugin.unapproved {
        // What approving (admin mode) or allowing (normal mode) means, what it asks for, and
        // the button.
        let pick = |admin, user| t(if plugin.admin { admin } else { user });
        p.space(4.0);
        if changed {
            let note = pick("plugins.approve_changed_note", "plugins.allow_changed_note");
            label(p, Style::USUAL.color(parts::warning(theme, 1.0)).of(note));
        }
        hint(p, pick("plugins.approve_hint", "plugins.allow_hint"), theme);
        if plugin.admin {
            may.insert(0, "plugins.perm_admin");
        }
        if may.is_empty() {
            may.push("plugins.perm_none");
        }
        ask_for(p, &may);
        if button(p, pick("plugins.approve", "plugins.allow")).clicked {
            actions.push(UiAction::ApprovePlugin(m.id.clone()));
        }
        p.space(4.0);
    } else if !may.is_empty() {
        // Always in view, not only before approving.
        ask_for(p, &may);
    }

    p.row(|p| {
        if plugin.running && button(p, t("plugins.restart")).clicked {
            actions.push(UiAction::RestartPlugin(m.id.clone()));
        }
        if plugin.revocable && plugin.unapproved != Some(false) {
            if button(p, t("plugins.revoke")).tip(p, t("plugins.revoke_hint")).clicked {
                actions.push(UiAction::RevokePlugin(m.id.clone()));
            }
        }
    });
    let settings = m.ordered_settings();
    if !settings.is_empty() {
        p.space(6.0);
        label(p, Style::size(12.0).of(t("plugins.settings")));
    }
    for (key, spec) in settings {
        let mut value = plugin.settings.get(key).cloned().unwrap_or_else(|| spec.default_value());
        let name = Id::new(("plugin setting", &m.id, key));
        // What is being typed goes on when something comes or goes above.
        if p.named(name, |p| setting(p, theme, name, spec, language, &mut value, t("plugins.reset_default"))) {
            actions.push(UiAction::SetPluginSetting(m.id.clone(), key.clone(), value));
        }
    }
    if !plugin.log.is_empty() {
        fold(p, t("plugins.log"), |p| {
            for line in plugin.log.iter().rev().take(40).rev() {
                label(p, Style::size(12.0).mono().color(parts::dim(theme, 0.82)).of(line));
            }
        });
    }
}

/// One of the settings a plugin asked for. True when it was changed.
fn setting(p: &mut Part, theme: &Theme, name: Id, spec: &PluginSettingSpec, language: Language, value: &mut PluginSettingValue, reset: &str) -> bool {
    p.row(|p| {
        p.right();
        let default = spec.default_value();
        let back = p.only_if(!value.same(&default), |p| button(p, PushButton { low: true, ..PushButton::of(reset) })).clicked;
        if back {
            *value = default;
        }
        let new = control(p, name, spec, language, value);
        let changed = back || new.is_some();
        if let Some(new) = new {
            *value = new;
        }
        p.left();
        p.stack(|p| {
            p.gaps.gap.y = 3.0;
            label(p, Style::size(12.0).of(spec.label_for(language)));
            if !spec.description.is_empty() {
                hint(p, &spec.description, theme);
            }
        });
        changed
    })
}

/// Returns the value it was changed to.
fn control(p: &mut Part, name: Id, spec: &PluginSettingSpec, language: Language, value: &PluginSettingValue) -> Option<PluginSettingValue> {
    match spec.kind {
        PluginSettingKind::Bool => {
            let mut on = value.as_bool();
            check(p, &mut on, "").changed.then_some(PluginSettingValue::Bool(on))
        }
        PluginSettingKind::Int => {
            let mut v = value.as_i64();
            let r = match (spec.min, spec.max) {
                (Some(min), Some(max)) => {
                    let step = spec.step.filter(|s| *s >= 1.0).unwrap_or(1.0);
                    slider(p, &mut v, Slider { step, suffix: &spec.unit, ..Slider::of(min as i64..=max as i64) })
                }
                _ => number(p, &mut v, Number { suffix: &spec.unit, ..Number::any::<i64>() }),
            };
            r.changed.then_some(PluginSettingValue::Integer(v))
        }
        PluginSettingKind::Float => {
            let mut v = value.as_f64();
            let range = spec.min.unwrap_or(0.0)..=spec.max.unwrap_or(1.0);
            let step = spec.step.filter(|s| *s > 0.0).unwrap_or(0.0);
            let r = slider(p, &mut v, Slider { step, suffix: &spec.unit, ..range.into() });
            r.changed.then_some(PluginSettingValue::Float(v))
        }
        PluginSettingKind::Color => {
            let [r, g, b] = value.as_color();
            let mut c = Color::rgb(r, g, b);
            let changed = color_choice(p, &mut c).changed;
            let [r, g, b, _] = c.0;
            changed.then_some(PluginSettingValue::Color([r, g, b]))
        }
        PluginSettingKind::String => {
            let mut text = value.as_str();
            field(p, &mut text, Field { name: Some(name), width: 180.0, ..Field::USUAL }).changed.then_some(PluginSettingValue::String(text))
        }
        PluginSettingKind::Enum => {
            let now = value.as_str();
            let mut new = None;
            list(p, name, &now, 150.0, |p| {
                for o in &spec.options {
                    if choice(p, now == o.value, o.label_for(language)).clicked {
                        new = Some(PluginSettingValue::String(o.value.clone()));
                    }
                }
            });
            new
        }
    }
}
