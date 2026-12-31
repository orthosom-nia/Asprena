use asprena_core::config::{CaptureConfig, CaptureCursor};
use asprena_core::theme::Theme;
use asprena_gui::{button, label, Frame, Padding, Part, Scroll, Style};

use super::texts;
use crate::state::{AppState, SourceKind, UiAction};
use crate::ui::icons::Icon;
use crate::ui::parts::{self, details, hint, section, setting_toggle, slider_u32};

/// How every panel is captured.
pub fn all_panels(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let (t, usual) = (texts(state), CaptureConfig::default());
    section(p, theme, t("capture.title"), |p| {
        if slider_u32(p, theme, t("capture.fps"), &mut state.cfg.capture.target_fps, usual.target_fps, 5..=144, " fps") {
            state.mark_dirty();
        }
    });
    let c = &state.cfg.capture;
    let changed = [c.capture_cursor != usual.capture_cursor];
    details(p, theme, state.language, "capture", &changed, |p| {
        let c = &mut state.cfg.capture;
        let mut cursor = c.capture_cursor == CaptureCursor::Embedded;
        if setting_toggle(p, theme, t("capture.cursor"), "", &mut cursor, usual.capture_cursor == CaptureCursor::Embedded) {
            c.capture_cursor = if cursor { CaptureCursor::Embedded } else { CaptureCursor::Hidden };
            state.mark_dirty();
        }
    });
}

/// The displays and windows that can become a panel.
pub fn add(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let t = texts(state);
    section(p, theme, t("capture.sources"), |p| {
        let count = t("capture.window_count").replace("{n}", &state.sources.len().to_string());
        label(p, Style::size(12.0).color(parts::dim(theme, 0.93)).of(&count));
        p.space(4.0);
        let mut add = None;
        let row = Frame { fill: parts::bg(theme, 0.4), rounding: 8.0, padding: Padding::all(8.0), ..Default::default() };
        p.scroll(Scroll::vertical().max(320.0), "sources", |p| {
            for s in &state.sources {
                p.boxed(&row, |p| {
                    p.row(|p| {
                        p.right();
                        if s.is_added(&state.cfg.panels) {
                            label(p, Style::size(12.0).color(parts::dim(theme, 0.82)).of(t("capture.added")));
                        } else if button(p, t("capture.add_panel")).clicked {
                            add = Some(s.capture_source());
                        }
                        p.left();
                        let icon = if s.kind == SourceKind::Monitor { Icon::Monitor } else { Icon::Window };
                        parts::label_icon(p, icon, 18.0, parts::accent(theme, 0.8));
                        p.stack(|p| {
                            label(p, Style::size(12.0).color(parts::text(theme, 0.95)).of(&s.title));
                            let detail = format!("{} · {}×{}", s.detail, s.width, s.height);
                            label(p, Style::size(12.0).color(parts::dim(theme, 0.86)).of(&detail));
                        });
                    });
                });
                p.space(3.0);
            }
        });
        if let Some(source) = add {
            state.push_action(UiAction::AddPanel(source));
        }
        hint(p, t("capture.permission"), theme);
    });
}
