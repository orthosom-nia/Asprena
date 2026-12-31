use asprena_core::config::GeneralConfig;
use asprena_core::theme::Theme;
use asprena_core::update::{Channel, Mode};
use asprena_gui::{button, label, Part, Style};

use crate::state::{AppState, UiAction, UpdateUi};
use crate::ui::install;
use crate::ui::parts::{self, combo, hint, section, setting_toggle};

const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn about(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let dim = parts::dim(theme, 0.9);
    section(p, theme, "Asprena", |p| {
        label(p, Style::size(12.0).of(state.t("about.what")));
        label(p, Style::size(12.0).color(dim).of(&state.t("about.version").replace("{version}", VERSION)));
        install::standing(p, state, theme);
        p.space(4.0);
        label(p, Style::size(12.0).of(state.t("about.license")));
        label(p, Style::size(12.0).of(state.t("about.privacy")));
        p.space(4.0);
        p.row(|p| {
            if button(p, state.t("about.copy_diagnostics")).clicked {
                state.push_action(UiAction::CopyText(diagnostics(state)));
                state.status(state.t("about.copied"));
            }
            if button(p, state.t("tutorial.replay")).clicked {
                state.push_action(UiAction::ReplayTutorial);
            }
        });
    });
    section(p, theme, state.t("update.title"), |p| updates(p, state, theme));
    section(p, theme, state.t("about.system"), |p| {
        let config = state.paths.config_file().display().to_string();
        let system = &state.platform;
        for (key, value) in [("about.os", &system.os), ("about.gpu", &system.gpu), ("about.steamvr", &system.steamvr), ("general.config_path", &config)] {
            p.row(|p| {
                label(p, Style::size(12.0).color(dim).of(state.t(key)));
                label(p, Style::size(12.0).color(parts::text(theme, 0.9)).of(value));
            });
        }
        // Only true with asprena.portable beside the exe.
        if state.paths.portable {
            hint(p, state.t("general.portable_hint"), theme);
        }
    });
    super::performance::measured(p, state, theme);
    section(p, theme, state.t("about.third_party"), |p| {
        hint(p, state.t("about.openvr"), theme);
        if button(p, state.t("about.source")).clicked {
            state.push_action(UiAction::OpenUrl("https://github.com/orthosom-nia/Asprena".into()));
        }
    });
}

fn updates(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let usual = GeneralConfig::default();
    let mut mode = state.cfg.general.auto_update;
    let explain = match mode {
        Mode::Auto => "update.mode_auto_hint",
        Mode::Ask => "update.mode_ask_hint",
        Mode::Notify => "update.mode_notify_hint",
        Mode::Off => "update.mode_off_hint",
    };
    let title = format!("{}\n{}", state.t("update.mode"), state.t(explain));
    let modes = [(Mode::Auto, "update.mode_auto"), (Mode::Ask, "update.mode_ask"), (Mode::Notify, "update.mode_notify"), (Mode::Off, "update.mode_off")];
    if combo(p, theme, &title, &mut mode, usual.auto_update, &modes.map(|(m, key)| (m, state.t(key)))) {
        state.cfg.general.auto_update = mode;
        state.mark_dirty();
    }
    let sign_in = state.t("update.sign_in");
    if p.only_if(mode != Mode::Off, |p| setting_toggle(p, theme, sign_in, "", &mut state.cfg.general.check_at_sign_in, usual.check_at_sign_in)) {
        state.mark_dirty();
    }
    let show_history = state.t("update.show_history");
    if setting_toggle(p, theme, show_history, "", &mut state.cfg.general.show_changelog, usual.show_changelog) {
        state.mark_dirty();
    }
    // Without a key a version can be seen, but not put in.
    let keyed = crate::update::enabled();
    let busy = matches!(state.update, UpdateUi::Looking | UpdateUi::Getting | UpdateUi::Installing | UpdateUi::AfterVr(_));
    let before = Channel::or_of(state.cfg.general.update_channel, VERSION);
    let mut channel = before;
    let options = [(Channel::Stable, state.t("update.stable")), (Channel::Beta, state.t("update.beta"))];
    if p.only_if(!busy, |p| combo(p, theme, state.t("update.channel"), &mut channel, Channel::or_of(None, VERSION), &options)) && channel != before {
        state.cfg.general.update_channel = Some(channel);
        state.mark_dirty();
        // What was found belongs to the other kind.
        state.update = if keyed { UpdateUi::Idle } else { UpdateUi::Off };
        if mode != Mode::Off {
            state.push_action(UiAction::CheckUpdate);
        }
    }
    let (words, version) = match &state.update {
        UpdateUi::Off => ("update.off", ""),
        UpdateUi::Idle => ("update.idle", ""),
        UpdateUi::Looking => ("update.looking", ""),
        UpdateUi::Latest => ("update.latest", ""),
        UpdateUi::Found(v) => (if keyed { "update.found" } else { "update.seen" }, v.as_str()),
        UpdateUi::Getting => ("update.getting", ""),
        UpdateUi::Ready(v) => ("update.ready", v.as_str()),
        UpdateUi::AfterVr(v) => ("update.after_vr", v.as_str()),
        UpdateUi::Installing => ("update.installing", ""),
        UpdateUi::Failed(why) => ("update.failed", why.as_str()),
    };
    let line = state.t(words).replace("{}", version);
    let color = match state.update {
        UpdateUi::Failed(_) => parts::danger(theme, 1.0),
        UpdateUi::Off => parts::dim(theme, 0.9),
        _ => parts::text(theme, 0.95),
    };
    label(p, Style::size(13.0).color(color).of(&line));
    let can_update = keyed && matches!(state.update, UpdateUi::Found(_) | UpdateUi::Ready(_));
    p.row(|p| {
        if p.only_if(!busy, |p| button(p, state.t("update.check_now")).clicked) {
            state.push_action(UiAction::CheckUpdate);
        }
        if p.only_if(can_update, |p| button(p, state.t("update.install")).clicked) {
            state.push_action(UiAction::InstallUpdate);
        }
        if button(p, state.t("update.history")).clicked {
            state.changelog_open = true;
        }
    });
}

fn diagnostics(state: &AppState) -> String {
    let (system, config) = (&state.platform, state.paths.config_file());
    format!(
        "Asprena {VERSION}\nOS: {}\nGPU: {}\nSteamVR: {}\nConfig: {}\nPanels: {}\nVR: {:?}",
        system.os,
        system.gpu,
        system.steamvr,
        config.display(),
        state.panels.len(),
        state.vr
    )
}
