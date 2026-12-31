use asprena_core::theme::Theme;
use asprena_gui::{button, field, label, Field, Frame, Id, Padding, Part, Scroll, Style};

use super::texts;
use crate::state::{AppState, UiAction};
use crate::ui::parts::{self, hint, section};

pub fn profiles(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let t = texts(state);
    section(p, theme, t("profiles.active"), |p| {
        label(p, Style::size(14.0).color(parts::accent(theme, 1.0)).of(&state.cfg.active_profile));
        hint(p, t("profiles.hint"), theme);
        p.space(4.0);
        let names: Vec<String> = state.cfg.profiles.keys().cloned().collect();
        p.scroll(Scroll::vertical().max(220.0), "profiles", |p| {
            for name in &names {
                row(p, state, theme, name);
                p.space(3.0);
            }
        });
        p.space(6.0);
        p.row(|p| {
            field(p, &mut state.profile_name_edit, Field { name: Some(Id::new("profile name")), ..Field::USUAL });
            if button(p, t("profiles.save_as")).clicked {
                let name = state.profile_name_edit.trim().to_string();
                if !name.is_empty() {
                    state.push_action(UiAction::SaveProfileAs(name));
                    state.profile_name_edit.clear();
                }
            }
            if button(p, t("profiles.import")).clicked {
                state.push_action(UiAction::ImportProfile);
            }
            if button(p, t("profiles.export")).clicked {
                state.push_action(UiAction::ExportProfile);
            }
        });
        // Import: pick one of the exported files (works in VR, no file dialog).
        let Some(files) = state.profile_files.clone() else { return };
        p.space(6.0);
        if files.is_empty() {
            hint(p, t("profiles.import_empty"), theme);
        }
        for path in files {
            let name = path.file_stem().unwrap_or_default().to_string_lossy().to_string();
            p.row(|p| {
                label(p, Style::size(14.0).color(parts::text(theme, 0.95)).of(&name));
                if button(p, t("profiles.import_this")).clicked {
                    state.push_action(UiAction::ImportProfileFile(path));
                }
            });
        }
        hint(p, t("profiles.import_hint"), theme);
    });
}

fn row(p: &mut Part, state: &mut AppState, theme: &Theme, name: &String) {
    let t = texts(state);
    let active = *name == state.cfg.active_profile;
    // The accent on its own tint cannot be read in the light theme.
    let bright = if theme.dark { parts::accent(theme, 1.0) } else { parts::text(theme, 1.0) };
    let (fill, color) = if active { (parts::accent(theme, 0.24), bright) } else { (parts::bg(theme, 0.3), parts::text(theme, 0.9)) };
    p.boxed(&Frame { fill, rounding: 8.0, padding: Padding::all(8.0), ..Default::default() }, |p| {
        p.row(|p| {
            p.right();
            let id = Id::new(("delete profile", name));
            if name != "Default" && parts::press_twice(p, theme, &mut state.armed, id, t("app.delete"), t("app.press_again")) {
                state.push_action(UiAction::DeleteProfile(name.clone()));
            }
            if button(p, t("profiles.duplicate")).clicked {
                state.push_action(UiAction::DuplicateProfile(name.clone()));
            }
            if active {
                label(p, Style::size(12.0).color(bright).of(t("profiles.current")));
            } else if button(p, t("app.apply")).clicked {
                state.push_action(UiAction::SwitchProfile(name.clone()));
            }
            p.left();
            label(p, Style::size(13.0).color(color).of(name));
        });
    });
}
