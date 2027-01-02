use asprena_core::config::{GeneralConfig, Language, PerformanceConfig};
use asprena_core::theme::Theme;
use asprena_core::uac::Installed;
use asprena_gui::{button, label, Id, Part, Style};

use crate::state::{AppState, UiAction};
use crate::ui::install;
use crate::ui::parts::{self, combo, details, hint, plain_toggle, section, setting_toggle, slider_u32};

pub fn general(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let usual = GeneralConfig::default();
    section(p, theme, state.t("general.title"), |p| {
        let now = state.cfg.general.language;
        let mut language = now;
        // Always English, whatever the UI language, so someone who switched to a
        // language they cannot read can still find this setting.
        if combo(p, theme, "Language", &mut language, now, &[(Language::En, "English"), (Language::Ja, "日本語")]) {
            state.push_action(UiAction::SetLanguage(language));
        }
        super::performance::mode(p, state, theme);
        p.space(6.0);
        let start = state.t("general.start_with_steamvr");
        if setting_toggle(p, theme, start, "", &mut state.cfg.general.start_with_steamvr, usual.start_with_steamvr) {
            state.mark_dirty();
        }
        let splash = state.t("general.show_splash");
        if setting_toggle(p, theme, splash, "", &mut state.cfg.general.show_splash, usual.show_splash) {
            state.mark_dirty();
        }
        // Only an installed copy may use admin mode:
        // elsewhere it is off, with the reason and the way out below it.
        let allowed = state.install.admin_allowed;
        let mut admin = state.cfg.general.run_as_admin && allowed;
        let elevated = crate::elevation::is_elevated();
        // On, but the task could not start this copy with admin rights.
        let not_working = admin && !elevated;
        let explain = if !allowed || not_working {
            ""
        } else if elevated {
            state.t("general.run_as_admin_hint_on")
        } else {
            state.t("general.run_as_admin_hint_off")
        };
        if p.only_if(allowed, |p| plain_toggle(p, theme, state.t("general.run_as_admin"), explain, &mut admin)) {
            state.push_action(UiAction::SetRunAsAdmin(admin));
        }
        if !allowed {
            install::admin_needs_install(p, state, theme);
        } else if not_working {
            label(p, Style::size(13.0).color(parts::warning(theme, 1.0)).of(state.t("general.run_as_admin_not_working")));
            if button(p, state.t("general.run_as_admin_again")).clicked {
                state.push_action(UiAction::SetRunAsAdmin(true));
            }
        } else if admin && state.install.uac_helper != Installed::Ready {
            // Already elevated: setting admin mode up again installs it without asking UAC.
            let why = if state.install.uac_helper == Installed::Missing { "general.uac_missing" } else { "general.uac_outdated" };
            label(p, Style::size(13.0).color(parts::warning(theme, 1.0)).of(state.t(why)));
            if button(p, state.t("general.uac_install")).clicked {
                state.push_action(UiAction::SetRunAsAdmin(true));
            }
        }
    });
    let c = &state.cfg.general;
    let usual_fps = PerformanceConfig::default().target_fps;
    let changed = [
        state.cfg.performance.target_fps != usual_fps,
        c.minimize_to_tray != usual.minimize_to_tray,
        c.close_to_tray != usual.close_to_tray,
        c.write_logs != usual.write_logs,
    ];
    details(p, theme, state.language, "general", &changed, |p| {
        let t = super::texts(state);
        let fps = &mut state.cfg.performance.target_fps;
        let mut changed = slider_u32(p, theme, t("performance.target_fps"), fps, usual_fps, 30..=144, " fps");
        let c = &mut state.cfg.general;
        for (key, value, usual) in [
            ("general.tray", &mut c.minimize_to_tray, usual.minimize_to_tray),
            ("general.close_to_tray", &mut c.close_to_tray, usual.close_to_tray),
            ("general.logs", &mut c.write_logs, usual.write_logs),
        ] {
            changed |= setting_toggle(p, theme, t(key), "", value, usual);
        }
        if changed {
            state.mark_dirty();
        }
        p.space(4.0);
        let path = format!("{}: {}", state.t("general.log_path"), state.paths.log_dir.display());
        label(p, Style::size(12.0).color(parts::dim(theme, 0.9)).of(&path));
        if button(p, state.t("general.open_logs")).clicked {
            state.push_action(UiAction::OpenLogFolder);
        }
    });
    super::profiles::profiles(p, state, theme);
    section(p, theme, state.t("general.reset"), |p| {
        let (reset, again) = (state.t("general.reset_all"), state.t("app.press_again"));
        if parts::press_twice(p, theme, &mut state.armed, Id::new("reset all"), reset, again) {
            state.push_action(UiAction::ResetConfig);
        }
        hint(p, state.t("general.reset_hint"), theme);
    });
}
