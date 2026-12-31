use asprena_core::config::{NotificationConfig, ToastPosition};
use asprena_core::notifications::{Notification, NotificationKind};
use asprena_core::theme::Theme;
use asprena_gui::{button, label, Part, Scroll, Style};

use super::texts;
use crate::state::{AppState, UiAction};
use crate::ui::parts::{self, combo, details, moved, section, setting_toggle, slider_f32};

pub fn notifications(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let usual = NotificationConfig::default();
    section(p, theme, state.t("notifications.title"), |p| {
        let t = texts(state);
        let positions = [
            (ToastPosition::Top, t("notifications.pos_top")),
            (ToastPosition::TopLeft, t("notifications.pos_tl")),
            (ToastPosition::TopRight, t("notifications.pos_tr")),
            (ToastPosition::BottomLeft, t("notifications.pos_bl")),
            (ToastPosition::BottomRight, t("notifications.pos_br")),
            (ToastPosition::WristMenu, t("notifications.pos_wrist_menu")),
        ];
        let c = &mut state.cfg.notifications;
        let mut changed = setting_toggle(p, theme, t("notifications.enabled"), "", &mut c.enabled, usual.enabled);
        changed |= setting_toggle(p, theme, t("notifications.desktop"), t("notifications.desktop_hint"), &mut c.listen_desktop, usual.listen_desktop);
        changed |= combo(p, theme, t("notifications.position"), &mut c.toast_position, usual.toast_position, &positions);
        changed |= setting_toggle(p, theme, t("notifications.sound"), "", &mut c.sound, usual.sound);
        if changed {
            state.mark_dirty();
        }
        p.row(|p| {
            if button(p, t("notifications.test")).clicked {
                state.push_action(UiAction::TestNotification);
            }
            if button(p, t("notifications.clear_all")).clicked {
                state.push_action(UiAction::ClearNotifications);
            }
        });
        let access = format!("{}: {}", t("notifications.permission"), t(state.platform.notification_access.key()));
        label(p, Style::size(12.0).color(parts::dim(theme, 0.93)).of(&access));
        if button(p, t("notifications.open_settings")).clicked {
            state.push_action(UiAction::OpenWindowsNotificationSettings);
        }
    });
    section(p, theme, state.t("notifications.history_title"), |p| {
        let history = state.journal.history();
        if history.is_empty() {
            label(p, Style::USUAL.color(parts::dim(theme, 0.86)).of(state.t("notifications.none")));
            return;
        }
        p.scroll(Scroll::vertical().max(300.0), "history", |p| {
            for n in history.iter().rev().take(30) {
                row(p, theme, n);
            }
        });
    });
    let c = &state.cfg.notifications;
    let changed = [moved(c.popup_seconds, usual.popup_seconds), moved(c.volume, usual.volume)];
    details(p, theme, state.language, "notifications", &changed, |p| {
        let t = texts(state);
        let c = &mut state.cfg.notifications;
        let mut changed = slider_f32(p, theme, t("notifications.duration"), &mut c.popup_seconds, usual.popup_seconds, 1.0..=20.0, " s");
        changed |= slider_f32(p, theme, t("notifications.volume"), &mut c.volume, usual.volume, 0.0..=1.0, "");
        if changed {
            state.mark_dirty();
        }
    });
}

fn row(p: &mut Part, theme: &Theme, n: &Notification) {
    let color = match n.kind {
        NotificationKind::Success => parts::success(theme, 1.0),
        NotificationKind::Warning => parts::warning(theme, 1.0),
        NotificationKind::Error => parts::danger(theme, 1.0),
        _ => parts::accent(theme, 0.8),
    };
    p.row(|p| {
        parts::status_dot(p, color, 10.0);
        p.stack(|p| {
            label(p, Style::size(12.0).color(parts::text(theme, 0.9)).of(&n.title));
            let from = format!("{} · {}", n.app_name, n.timestamp.format("%H:%M"));
            label(p, Style::size(12.0).color(parts::dim(theme, 0.82)).of(&from));
        });
    });
}
